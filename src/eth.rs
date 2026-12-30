//! The Ethernet data path (docs/spec/datapath.md, docs/spec/steering.md):
//! one EQ for page requests and port changes, a send CQ and SQ behind a
//! TIS, a receive CQ and RQ behind a direct TIR, and a NIC RX flow table
//! whose one match-all entry sends every frame the vport receives to that
//! TIR. Everything is polled; nothing is armed and no interrupt is used.
//!
//! The SNP's receive filter runs in software (`snp.rs`), so the vport is
//! asked for its own MAC, all multicast and, until a first hardware run
//! shows unicast arrives without it, everything (docs/spec/steering.md 5.6).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{fence, Ordering};

use core::time::Duration;

use uefi::boot;

use crate::cmd::BAR;
use crate::dma::{DmaBuf, Mem, PAGE};
use crate::hca::{self, input, Failed, Hca};
use crate::layout::{self, cqe, get, mtu, op, pddr, pplm, put, put32, put64, wqe};
use crate::pci::PciIo;

/// The largest frame ever handed to or taken from the SNP: a jumbo packet,
/// its header and a VLAN tag. A port that passes less has a smaller one
/// (`Eth::max_frame`, #7).
const MAX_FRAME: usize = (mtu::JUMBO + mtu::HEADER) as usize;
/// Receive buffer per WQE: bigger than any frame the port should pass, not
/// only the ones the SNP hands on. The Dell's network is jumbo (switch 9216)
/// and the vport is promiscuous, so a flooded jumbo frame reaches the RQ; one
/// over the scatter size is a Local_Length error, which takes the RQ to ERR
/// (PRM 7.12.7), and then nothing is received again. `snp.rs` drops whatever
/// is over `Eth::max_frame`, and `set_mtu` keeps the port's MTU under this.
const RX_BUF: usize = 10 * 1024;
/// Send copy buffer per slot: `MAX_FRAME` fits.
const TX_BUF: usize = 9 * 1024;
const _: () = assert!(MAX_FRAME <= TX_BUF && MAX_FRAME < RX_BUF);

/// Queue sizes (log2). The EQ carries only page requests and port events.
const LOG_EQ: u32 = 6;
const LOG_SQ: u32 = 6; // WQEBBs
const LOG_TX_CQ: u32 = 6;
const LOG_RQ: u32 = 8;
const LOG_RX_CQ: u32 = 8;
/// A cyclic RQ WQE: one 16-byte scatter entry (docs/spec/datapath.md 5).
const LOG_RQ_STRIDE: u32 = 4;
/// TX copy buffers, one per WQEBB slot (a WQE starting there uses it).
const TX_SLOTS: usize = 1 << LOG_SQ;

/// Queue states (PRM Tables 57, 63).
const Q_RST: u32 = 0;
const Q_RDY: u32 = 1;
const Q_ERR: u32 = 3;
/// How often a queue in error is brought back before the driver gives up: an
/// error that returns every time is not one a reset cures (#31).
const REPAIRS: u32 = 16;

/// Port registers (PRM 11.1, Table 104) and the local port of a PF.
const REG_PTYS: u32 = 0x5004;
const REG_PAOS: u32 = 0x5006;
const LOCAL_PORT: u32 = 1;

/// Event types (docs/spec/datapath.md 9.2).
const EV_CQ_ERROR: u32 = 0x04;
const EV_PORT_CHANGE: u32 = 0x09;
const EV_PAGE_REQUEST: u32 = 0x0b;

/// Doorbell record page layout: one 64-byte line each.
const DBR_SQ: usize = 0x00;
const DBR_RQ: usize = 0x40;
const DBR_TX_CQ: usize = 0x80;
const DBR_RX_CQ: usize = 0xc0;

/// UAR page offsets (docs/spec/datapath.md 1.2).
const UAR_EQ_UPDATE: u64 = 0x48;
const UAR_BF: [u64; 2] = [0x800, 0x900];

/// A MAC address, printed the usual way.
pub struct Mac(pub [u8; 6]);

impl core::fmt::Display for Mac {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let m = self.0;
        write!(f, "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])
    }
}

/// Why `send` did not queue a frame.
pub enum Send {
    Full,
    TooLong,
    Broken,
}

/// A completion or event queue in DMA memory, polled.
struct Ring {
    buf: DmaBuf,
    num: u32,
    log: u32,
    cc: u32,
}

impl Ring {
    fn entry(&self, i: u32) -> Mem {
        self.buf.slice(((i & ((1 << self.log) - 1)) as usize) * cqe::SIZE, cqe::SIZE)
    }
}

/// A send WQE in flight.
struct Pending {
    index: u16,
    bbs: u16,
    /// The caller's buffer, for GetStatus; `NO_TOKEN` when nobody waits for it.
    token: usize,
}

/// No SNP caller's buffer is at 0.
const NO_TOKEN: usize = 0;

pub struct Eth {
    mac: [u8; 6],
    link: bool,
    speed: &'static str,
    /// PTYS's capability and operational protocols (PRM Table 108, and the
    /// adb's extended ones).
    modes: layout::Modes,
    /// The vport's own MTU, 0 for the port's (PRM 7.3).
    vport_mtu: u32,
    /// The largest packet the port carries, for `MaxPacketSize` (#7).
    mtu: u32,
    /// The standard FEC at bind (#8): set (or already so), no field for the
    /// speed, or why not.
    fec: Fec,
    /// What PDDR's module page says is plugged in.
    module: Option<layout::pddr::Module>,
    dbr: DmaBuf,
    eq: Ring,
    tx_cq: Ring,
    rx_cq: Ring,
    sq_buf: DmaBuf,
    tx_bufs: DmaBuf,
    rq_buf: DmaBuf,
    rx_bufs: DmaBuf,
    tis: u32,
    sqn: u32,
    rqn: u32,
    tir: u32,
    ft: u32,
    fg: u32,
    /// sq_wqebb_counter (16-bit, PRM 7.4.1.1).
    sq_pc: u16,
    bf: usize,
    inflight: VecDeque<Pending>,
    /// Tokens of frames the device has sent, for GetStatus.
    sent: VecDeque<usize>,
    /// RQ WQEs posted (rq_wqe_counter, 16-bit).
    rq_pc: u16,
    /// Received frames not yet taken: (slot, length).
    rx_ready: VecDeque<(u16, usize)>,
    /// The SQ went to error: nothing is sent until `repair` brings it back.
    broken: bool,
    /// The RQ went to error: nothing arrives until then.
    rx_broken: bool,
    /// Repairs left.
    repairs: u32,
    errors_logged: u32,
    uar_off: u64,
    lkey: u32,
    made: Objects,
}

/// Which device objects exist, for `close`.
#[derive(Default)]
struct Objects {
    eq: bool,
    tx_cq: bool,
    rx_cq: bool,
    tis: bool,
    sq: bool,
    rq: bool,
    tir: bool,
    ft: bool,
    fg: bool,
    fte: bool,
    l2_entry: bool,
}

fn pas(i: &mut [u8], at: usize, b: &DmaBuf) {
    for p in 0..b.pages {
        put64(i, at + 8 * p, b.dev + (p * PAGE) as u64);
    }
}

/// The data path's DMA memory, all or none (#22): what each is, and its size.
const BUFFERS: [(&str, usize); 8] = [
    ("doorbell records", PAGE),
    ("EQ", 64 << LOG_EQ),
    ("send CQ", 64 << LOG_TX_CQ),
    ("receive CQ", 64 << LOG_RX_CQ),
    ("SQ", wqe::WQEBB << LOG_SQ),
    ("send buffers", TX_SLOTS * TX_BUF),
    ("RQ", 16 << LOG_RQ),
    ("receive buffers", RX_BUF << LOG_RQ),
];

fn buffers(pci: &mut PciIo) -> Result<[DmaBuf; 8], Failed> {
    DmaBuf::all(pci, BUFFERS.map(|(_, n)| n)).map_err(|(i, e)| {
        let (what, bytes) = BUFFERS[i];
        alarm!("stormnic-mlx5: {bytes} bytes for the {what}: {:?}; the {i} before it freed", e.status());
        Failed
    })
}

/// A 16-byte command with one argument dword at 08h, output's 08h 23:0.
fn create_id(h: &mut Hca, pci: &mut PciIo, i: &[u8]) -> Result<u32, Failed> {
    let mut o = [0u8; 16];
    h.exec(pci, i, &mut o)?;
    Ok(get(&o, 0x08, 23, 0))
}

/// MODIFY_SQ or MODIFY_RQ from one state to another, nothing else changed
/// (docs/spec/datapath.md 6.5, 7).
fn modify_queue(h: &mut Hca, pci: &mut PciIo, opcode: u16, id: u32, from: u32, to: u32) -> Result<(), Failed> {
    let mut i = input(opcode, 0, 0x118);
    put(&mut i, 0x08, 31, 28, from);
    put(&mut i, 0x08, 23, 0, id);
    put(&mut i, 0x20, 23, 20, to);
    let mut o = [0u8; 16];
    h.exec(pci, &i, &mut o)
}

fn destroy(h: &mut Hca, pci: &mut PciIo, opcode: u16, id: u32) -> bool {
    h.simple(pci, opcode, 0, &[(0x08, id)]).is_ok()
}

/// ACCESS_REG read of a port register (docs/spec/cmd.md 6.20); its data.
fn read_reg(h: &mut Hca, pci: &mut PciIo, id: u32, len: usize) -> Result<Vec<u8>, Failed> {
    read_reg_at(h, pci, id, len, &[])
}

/// The same with more index fields (byte offset in the register, hi, lo, value).
fn read_reg_at(
    h: &mut Hca,
    pci: &mut PciIo,
    id: u32,
    len: usize,
    index: &[(usize, u32, u32, u32)],
) -> Result<Vec<u8>, Failed> {
    let i = read_input(id, len, index);
    let mut o = alloc::vec![0u8; 0x10 + len];
    h.exec(pci, &i, &mut o)?;
    o.drain(..0x10);
    Ok(o)
}

/// A read whose register may not be there (a diagnostic page, PMTU, the
/// module page): a refusal goes to the trace only, never an alarm, and the
/// caller says "not answered" (#22, finding 7a31e5a3418d).
fn read_optional(h: &mut Hca, pci: &mut PciIo, id: u32, len: usize, index: &[(usize, u32, u32, u32)]) -> Option<Vec<u8>> {
    let i = read_input(id, len, index);
    let mut o = alloc::vec![0u8; 0x10 + len];
    h.try_exec(pci, &i, &mut o).ok()?;
    o.drain(..0x10);
    Some(o)
}

/// ACCESS_REG's input for a read of `id` (docs/spec/cmd.md 6.20).
fn read_input(id: u32, len: usize, index: &[(usize, u32, u32, u32)]) -> Vec<u8> {
    let mut i = input(op::ACCESS_REG, 1, 0x10 + len);
    put(&mut i, 0x08, 15, 0, id);
    // local_port is the index field of every port register (HW-CHECK 15).
    put(&mut i, 0x10, 23, 16, LOCAL_PORT);
    if id == REG_PTYS {
        put(&mut i, 0x10, 2, 0, 0b100);
    }
    for &(off, hi, lo, v) in index {
        put(&mut i, 0x10 + off, hi, lo, v);
    }
    i
}

fn write_reg(h: &mut Hca, pci: &mut PciIo, id: u32, data: &[u8]) -> Result<(), Failed> {
    let mut o = alloc::vec![0u8; 0x10 + data.len()];
    h.exec(pci, &write_input(id, data), &mut o)
}

/// A write the driver can do without (PMTU): a refusal is no alarm. True if
/// the firmware took it.
fn write_optional(h: &mut Hca, pci: &mut PciIo, id: u32, data: &[u8]) -> bool {
    let mut o = alloc::vec![0u8; 0x10 + data.len()];
    h.try_exec(pci, &write_input(id, data), &mut o).is_ok()
}

/// ACCESS_REG's input for a write of `data` to `id` (docs/spec/cmd.md 6.20).
fn write_input(id: u32, data: &[u8]) -> Vec<u8> {
    let mut i = input(op::ACCESS_REG, 0, 0x10 + data.len());
    put(&mut i, 0x08, 15, 0, id);
    i[0x10..].copy_from_slice(data);
    i
}

/// How writing the standard FEC went at bind (#8). Whether the port's
/// speed holds its standard is judged when the line is made (`fec`), at
/// the speed it runs then (#22).
enum Fec {
    /// PPLM read, written where it differed, and read back.
    Written,
    /// PPLM refused a read, the write or the read-back.
    Failed(String),
}

impl Eth {
    /// The report's FEC part, with `fec_mode_active` read now if the link is up.
    pub fn fec(&self, h: &mut Hca, pci: &mut PciIo) -> layout::FecResult<'_> {
        match &self.fec {
            Fec::Failed(why) => layout::FecResult::Failed(why),
            Fec::Written => {
                // Read now, after the link wait, and judged at the speed the
                // link runs (or, with no link, the fastest it can).
                let r = read_reg(h, pci, pplm::ID, pplm::LEN).ok();
                let res = layout::fec_now(r.as_deref(), &self.modes, self.link, self.module());
                if let layout::FecResult::Standard { cap, admin, active } = res {
                    trace!("  PPLM now: cap {cap:#x}, admin {admin:#x}, fec_mode_active {active:#x?}");
                }
                if res.failed() {
                    let at = layout::media(&self.modes, self.link, self.module()).map_or("", |m| m.field);
                    alarm!("stormnic-mlx5: port {LOCAL_PORT}: FEC FAILED: the {at} field does not hold its standard");
                }
                res
            }
        }
    }
    /// The card's own account of the port's link (#13, docs/spec/linkdiag.md):
    /// one line per register group, read now. A register that does not
    /// answer says so on its line.
    pub fn diagnosis(&self, h: &mut Hca, pci: &mut PciIo) -> Vec<String> {
        use alloc::format;
        use layout::diag;
        let (o, hi, lo) = pddr::PAGE_SELECT;
        let page = |h: &mut Hca, pci: &mut PciIo, n: u32, ext: u32| {
            let (eo, ehi, elo) = diag::MODULE_INFO_EXT;
            read_optional(h, pci, pddr::ID, pddr::LEN, &[(o, hi, lo, n), (eo, ehi, elo, ext)])
        };
        let trouble = page(h, pci, diag::PAGE_TROUBLESHOOTING, 0);
        let oper = page(h, pci, diag::PAGE_OPERATION, 0);
        let down = page(h, pci, diag::PAGE_LINK_DOWN, 0);
        let dbm = page(h, pci, pddr::MODULE_INFO_PAGE, 0);
        let uw = page(h, pci, pddr::MODULE_INFO_PAGE, 1);
        let flags = page(h, pci, diag::PAGE_MODULE_FLAGS, 0);
        let ptys = read_optional(h, pci, REG_PTYS, 64, &[]);
        let paos = read_optional(h, pci, REG_PAOS, 16, &[]);
        let pplm = read_optional(h, pci, pplm::ID, pplm::LEN, &[]);
        let pmlp = read_optional(h, pci, diag::PMLP_ID, diag::PMLP_LEN, &[]);
        let lanes = diag::lanes(pmlp.as_deref());
        let or = |r: Option<String>, what: &str| r.unwrap_or_else(|| format!("{what}: not answered"));
        alloc::vec![
            or(trouble.as_deref().map(|r| format!("{}", diag::Troubleshooting(r))), "PDDR troubleshooting"),
            or(oper.as_deref().map(|r| format!("{}", diag::Operation(r))), "PDDR operation"),
            or(down.as_deref().map(|r| format!("{}", diag::LinkDown(r))), "PDDR last link down"),
            or(dbm.as_deref().map(|r| format!("{}", diag::Monitors { dbm: r, uw: uw.as_deref(), lanes })), "PDDR module"),
            or(flags.as_deref().map(|r| format!("{}", diag::Flags(r))), "PDDR module flags"),
            or(ptys.as_deref().map(|r| format!("{}", diag::Ptys(r))), "PTYS"),
            format!("{}", diag::PaosPplm { paos: paos.as_deref(), pplm: pplm.as_deref() }),
            or(pmlp.as_deref().map(|r| format!("{}", diag::Pmlp(r))), "PMLP"),
        ]
    }
    pub fn module(&self) -> Option<&layout::pddr::Module> {
        self.module.as_ref()
    }
    pub fn num(&self) -> u32 {
        LOCAL_PORT
    }
    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }
    pub fn link_up(&self) -> bool {
        self.link
    }
    /// PTYS's protocols as last read.
    pub fn modes(&self) -> layout::Modes {
        self.modes
    }
    /// The largest packet, without its header: the SNP's `MaxPacketSize`.
    pub fn mtu(&self) -> u32 {
        self.mtu
    }
    /// The largest frame, with its header and a VLAN tag.
    pub fn max_frame(&self) -> usize {
        (self.mtu + mtu::HEADER) as usize
    }

    /// What the port passes, read once it had its chance to link: the
    /// operational MTU may only be there then. It decides `MaxPacketSize`,
    /// so it comes before the SNP is installed.
    pub fn settle_mtu(&mut self, h: &mut Hca, pci: &mut PciIo) {
        let port = read_optional(h, pci, mtu::ID, mtu::LEN, &[]).map(|r| mtu::Port::read(&r));
        self.mtu = mtu::packet(port.as_ref(), self.vport_mtu);
        match port {
            Some(p) => {
                trace!("  PMTU now: max {}, admin {}, oper {}; vport {}: packets up to {}", p.max, p.admin, p.oper, self.vport_mtu, self.mtu);
                if p.overruns(RX_BUF as u32) {
                    say!("stormnic-mlx5: port MTU {} is over the {RX_BUF}-byte receive buffers: a frame that long stops receive", p.oper);
                }
            }
            None => trace!("  PMTU: not answered; packets up to {}", self.mtu),
        }
    }

    /// PAOS oper_status and PTYS eth_proto_oper: is the link up, how fast.
    pub fn refresh_link(&mut self, h: &mut Hca, pci: &mut PciIo) {
        let Ok(paos) = read_reg(h, pci, REG_PAOS, 16) else {
            return;
        };
        let up = get(&paos, 0, 3, 0) == 1;
        if let Ok(p) = read_reg(h, pci, REG_PTYS, 64) {
            self.modes = layout::Modes::read(&p);
        }
        let speed = layout::media(&self.modes, up, self.module()).filter(|m| m.running).map_or("", |m| m.speed);
        if up != self.link {
            note!(
                self.link,
                "stormnic-mlx5: port {} link {}{}{}",
                LOCAL_PORT,
                if up { "up" } else { "down" },
                if speed.is_empty() { "" } else { " " },
                speed
            );
        }
        self.link = up;
        self.speed = speed;
    }

    /// Wait up to `ms` for link, polling the events and PAOS.
    pub fn wait_link(&mut self, h: &mut Hca, pci: &mut PciIo, ms: u32) {
        let mut waited = 0;
        loop {
            self.poll(h, pci);
            self.refresh_link(h, pci);
            if self.link || waited >= ms {
                break;
            }
            boot::stall(Duration::from_millis(100));
            waited += 100;
        }
        trace!(
            "  link {} after {waited} ms{}",
            if self.link { "up" } else { "still down" },
            if self.speed.is_empty() { alloc::string::String::new() } else { alloc::format!(" ({})", self.speed) }
        );
    }

    /// Drain the EQ, the send CQ and the receive CQ.
    pub fn poll(&mut self, h: &mut Hca, pci: &mut PciIo) {
        self.poll_eq(h, pci);
        self.poll_tx();
        self.poll_rx();
        self.repair(h, pci);
    }

    /// Bring a queue that went to error back (#31): any state to RST by
    /// MODIFY, its counters to 0, then RST to RDY (PRM Figures 16 and 17,
    /// docs/spec/datapath.md 6.5). Firmware commands, so from `poll` only.
    fn repair(&mut self, h: &mut Hca, pci: &mut PciIo) {
        if self.repairs == 0 || !(self.broken || self.rx_broken) {
            return;
        }
        self.repairs -= 1;
        if self.broken {
            let r = self.repair_sq(h, pci);
            self.repaired("send", r.is_ok());
        }
        if self.rx_broken {
            let r = self.repair_rq(h, pci);
            // Refused: its buffers go round as before, and the next error
            // completion asks again.
            self.rx_broken = false;
            self.repaired("receive", r.is_ok());
        }
    }

    fn repaired(&mut self, what: &str, ok: bool) {
        if !ok {
            // The queue's state is not what a second try would need.
            self.repairs = 0;
        }
        say!(
            "stormnic-mlx5: {what} queue in error, {}{}",
            if ok { "reset" } else { "and the reset was refused" },
            if self.repairs == 0 { "; no more resets" } else { "" }
        );
    }

    fn repair_sq(&mut self, h: &mut Hca, pci: &mut PciIo) -> Result<(), Failed> {
        modify_queue(h, pci, op::MODIFY_SQ, self.sqn, Q_ERR, Q_RST)?;
        // What the queue still had to say, then what it never will: a frame
        // it lost is as gone as one lost on the wire, and its buffer goes back.
        self.poll_tx();
        while let Some(p) = self.inflight.pop_front() {
            self.retire(p.token);
        }
        self.sq_pc = 0;
        self.dbr.set_be32(DBR_SQ, 0);
        self.dbr.set_be32(DBR_SQ + 4, 0);
        modify_queue(h, pci, op::MODIFY_SQ, self.sqn, Q_RST, Q_RDY)?;
        self.broken = false;
        Ok(())
    }

    fn repair_rq(&mut self, h: &mut Hca, pci: &mut PciIo) -> Result<(), Failed> {
        modify_queue(h, pci, op::MODIFY_RQ, self.rqn, Q_ERR, Q_RST)?;
        self.poll_rx();
        self.rx_ready.clear();
        self.start_rq(h, pci)
    }

    /// Fill the RQ, which is in RST, and make it RDY. The WQEs are written
    /// first, but the doorbell record must read 0 until the RQ is RDY
    /// (datapath.md 6.5); then it hands them all over.
    fn start_rq(&mut self, h: &mut Hca, pci: &mut PciIo) -> Result<(), Failed> {
        let lkey = self.lkey;
        self.rq_pc = 0;
        for _ in 0..1u32 << LOG_RQ {
            self.post_rx(lkey);
        }
        self.dbr.set_be32(DBR_RQ, 0);
        modify_queue(h, pci, op::MODIFY_RQ, self.rqn, Q_RST, Q_RDY)?;
        fence(Ordering::SeqCst);
        self.dbr.set_be32(DBR_RQ, u32::from(self.rq_pc));
        Ok(())
    }

    /// A frame is done with: its caller may have the buffer back.
    fn retire(&mut self, token: usize) {
        if token != NO_TOKEN {
            self.sent.push_back(token);
        }
    }

    /// The SNP's user is gone, and its buffers with it: none of them may
    /// reach the next one (#32). The frames were copied, so those still in
    /// the queue go out.
    pub fn forget_sent(&mut self) {
        self.sent.clear();
        for p in &mut self.inflight {
            p.token = NO_TOKEN;
        }
    }

    /// Is the send queue in error, past repair?
    pub fn broken(&self) -> bool {
        self.broken
    }

    /// Does a queue wait for `poll` to bring it back?
    pub fn needs_repair(&self) -> bool {
        self.repairs != 0 && (self.broken || self.rx_broken)
    }

    /// Drain the receive CQ alone: reads of host memory and one doorbell
    /// record write, no command, so it may run in a notify function (#19).
    pub fn poll_receive(&mut self) {
        self.poll_rx();
    }

    fn poll_eq(&mut self, h: &mut Hca, pci: &mut PciIo) {
        let mut any = false;
        let mut pages = false;
        let mut port = false;
        loop {
            let e = self.eq.entry(self.eq.cc);
            if !cqe::eqe_ready(e.u8(0x3f), self.eq.cc, self.eq.log) {
                break;
            }
            fence(Ordering::SeqCst);
            let kind = u32::from(e.u8(0x01));
            match kind {
                EV_PAGE_REQUEST => pages = true,
                EV_PORT_CHANGE => port = true,
                EV_CQ_ERROR => say!(
                    "stormnic-mlx5: CQ error event: CQ {:#x} syndrome {:#x}",
                    e.be32(0x20) & 0xff_ffff,
                    e.u8(0x2b)
                ),
                _ => trace!("stormnic-mlx5: event type {kind:#x} sub-type {:#x}", e.u8(0x03)),
            }
            self.eq.cc = self.eq.cc.wrapping_add(1);
            any = true;
        }
        if any {
            let v = (self.eq.num << 24) | (self.eq.cc & 0xff_ffff);
            let _ = pci.mem_write32(BAR, h.uar_off + UAR_EQ_UPDATE, v.to_be());
        }
        if pages {
            hca::page_request(h, pci);
        }
        if port {
            self.refresh_link(h, pci);
        }
    }

    fn cq_next(cq: &mut Ring) -> Option<Mem> {
        let e = cq.entry(cq.cc);
        if !cqe::ready(e.u8(cqe::OP_OWN), cq.cc, cq.log) {
            return None;
        }
        fence(Ordering::SeqCst);
        cq.cc = cq.cc.wrapping_add(1);
        Some(e)
    }

    fn cq_update(&self, dbr: usize, cq: &Ring) {
        fence(Ordering::SeqCst);
        self.dbr.set_be32(dbr, cq.cc & 0xff_ffff);
    }

    /// The first error is the cause; the flushed WQEs after it are not news.
    fn log_error(&mut self, what: &str, e: &Mem) {
        if e.u8(cqe::ERR_SYNDROME) != cqe::SYNDROME_FLUSHED && self.errors_logged < 8 {
            self.errors_logged += 1;
            say!(
                "stormnic-mlx5: {what} completion error: syndrome {:#x} vendor {:#x}, WQE counter {}",
                e.u8(cqe::ERR_SYNDROME),
                e.u8(cqe::ERR_VENDOR),
                e.be16(cqe::WQE_COUNTER)
            );
        }
    }

    fn poll_tx(&mut self) {
        let mut any = false;
        while let Some(e) = Self::cq_next(&mut self.tx_cq) {
            any = true;
            let opcode = e.u8(cqe::OP_OWN) >> 4;
            let counter = e.be16(cqe::WQE_COUNTER);
            if opcode == cqe::OP_REQ_ERR {
                self.log_error("send", &e);
                self.broken = true;
            } else if opcode != cqe::OP_REQ {
                trace!("stormnic-mlx5: send CQE opcode {opcode:#x}");
            }
            // Completions come in order; retire everything up to this WQE.
            while let Some(p) = self.inflight.pop_front() {
                self.retire(p.token);
                if p.index == counter {
                    break;
                }
            }
        }
        if any {
            let cq = &self.tx_cq;
            self.cq_update(DBR_TX_CQ, cq);
        }
    }

    fn poll_rx(&mut self) {
        let mut any = false;
        while let Some(e) = Self::cq_next(&mut self.rx_cq) {
            any = true;
            let opcode = e.u8(cqe::OP_OWN) >> 4;
            let slot = e.be16(cqe::WQE_COUNTER) & ((1 << LOG_RQ) - 1);
            if opcode == cqe::OP_RESP_SEND {
                let len = e.be32(cqe::BYTE_CNT) as usize;
                self.rx_ready.push_back((slot, len.min(RX_BUF)));
            } else {
                if opcode == cqe::OP_RESP_ERR {
                    self.log_error("receive", &e);
                    self.rx_broken = true;
                }
                // Give the buffer straight back.
                self.rx_ready.push_back((slot, 0));
            }
        }
        if any {
            let cq = &self.rx_cq;
            self.cq_update(DBR_RX_CQ, cq);
        }
    }

    fn rx_slot(&self, slot: u16) -> Mem {
        self.rx_bufs.slice(usize::from(slot) * RX_BUF, RX_BUF)
    }

    /// Post the receive WQE at the RQ's producer position (one scatter
    /// entry, docs/spec/datapath.md 5) and hand it to the device.
    fn post_rx(&mut self, lkey: u32) {
        let slot = self.rq_pc & ((1 << LOG_RQ) - 1);
        let w = self.rq_buf.slice(usize::from(slot) * 16, 16);
        let b = self.rx_slot(slot);
        w.set_be32(0, RX_BUF as u32);
        w.set_be32(4, lkey);
        w.set_be64(8, b.dev);
        self.rq_pc = self.rq_pc.wrapping_add(1);
        fence(Ordering::SeqCst);
        self.dbr.set_be32(DBR_RQ, u32::from(self.rq_pc));
    }

    /// Has a frame arrived (polling first)?
    pub fn rx_ready(&mut self) -> bool {
        self.drop_empty();
        !self.rx_ready.is_empty()
    }

    /// Recycle completions that carry no frame.
    fn drop_empty(&mut self) {
        while self.rx_ready.front().is_some_and(|&(_, len)| len == 0) {
            self.pop_rx();
        }
    }

    /// The oldest received frame, left in place.
    pub fn peek_rx(&mut self) -> Option<(Mem, usize)> {
        self.drop_empty();
        let &(slot, len) = self.rx_ready.front()?;
        Some((self.rx_slot(slot), len))
    }

    /// Done with the oldest received frame: its buffer goes back to the RQ.
    /// Completions arrive in posting order, so the slot freed is the one
    /// the producer position names next.
    pub fn pop_rx(&mut self) {
        if self.rx_ready.pop_front().is_some() {
            let lkey = self.lkey;
            self.post_rx(lkey);
        }
    }

    pub fn sent_pending(&self) -> bool {
        !self.sent.is_empty()
    }

    pub fn take_sent(&mut self) -> Option<usize> {
        self.sent.pop_front()
    }

    /// Queue one frame; `token` comes back from `take_sent` once sent.
    pub fn send(&mut self, pci: &mut PciIo, frame: &[u8], token: usize) -> Result<(), Send> {
        if self.broken {
            return Err(Send::Broken);
        }
        if frame.len() > self.max_frame() || frame.len() < 14 {
            return Err(Send::TooLong);
        }
        self.poll_tx();
        let used: usize = self.inflight.iter().map(|p| usize::from(p.bbs)).sum();
        if used + wqe::MAX / wqe::WQEBB > (1 << LOG_SQ) {
            return Err(Send::Full);
        }
        let index = self.sq_pc;
        let slot = usize::from(index) % TX_SLOTS;
        let b = self.tx_bufs.slice(slot * TX_BUF, TX_BUF);
        b.write(0, frame);
        let mut w = [0u8; wqe::MAX];
        let bbs = wqe::send(&mut w, index, self.sqn, frame, self.lkey, b.dev);
        for bb in 0..bbs {
            let at = (usize::from(index) + bb) % (1 << LOG_SQ);
            self.sq_buf.write(at * wqe::WQEBB, &w[bb * wqe::WQEBB..(bb + 1) * wqe::WQEBB]);
        }
        self.sq_pc = index.wrapping_add(bbs as u16);
        self.inflight.push_back(Pending { index, bbs: bbs as u16, token });
        // PRM 7.4.3.1: WQE, then the doorbell record, then the doorbell.
        // The SQ's counter goes in both halves of its record (HW-CHECK).
        fence(Ordering::SeqCst);
        self.dbr.set_be32(DBR_SQ, u32::from(self.sq_pc));
        self.dbr.set_be32(DBR_SQ + 4, u32::from(self.sq_pc));
        fence(Ordering::SeqCst);
        let db = u64::from_le_bytes(w[..8].try_into().unwrap());
        let _ = pci.mem_write64(BAR, self.uar_off + UAR_BF[self.bf], db);
        self.bf ^= 1;
        Ok(())
    }
}

/// Build the data path. A failure part way destroys what exists.
pub fn open(h: &mut Hca, pci: &mut PciIo) -> Result<Eth, Failed> {
    if !h.caps.nic_flow_table || !h.caps.ft_support {
        alarm!("stormnic-mlx5: no NIC receive flow table (nic_flow_table {}, ft_support {})", h.caps.nic_flow_table, h.caps.ft_support);
        return Err(Failed);
    }
    let [dbr, eq, tx_cq, rx_cq, sq_buf, tx_bufs, rq_buf, rx_bufs] = buffers(pci)?;
    let mut e = Eth {
        mac: [0; 6],
        link: false,
        speed: "",
        modes: layout::Modes::default(),
        vport_mtu: 0,
        mtu: mtu::ORDINARY,
        fec: Fec::Written,
        module: None,
        dbr,
        eq: Ring { buf: eq, num: 0, log: LOG_EQ, cc: 0 },
        tx_cq: Ring { buf: tx_cq, num: 0, log: LOG_TX_CQ, cc: 0 },
        rx_cq: Ring { buf: rx_cq, num: 0, log: LOG_RX_CQ, cc: 0 },
        sq_buf,
        tx_bufs,
        rq_buf,
        rx_bufs,
        tis: 0,
        sqn: 0,
        rqn: 0,
        tir: 0,
        ft: 0,
        fg: 0,
        sq_pc: 0,
        bf: 0,
        inflight: VecDeque::new(),
        sent: VecDeque::new(),
        rq_pc: 0,
        rx_ready: VecDeque::new(),
        broken: false,
        rx_broken: false,
        repairs: REPAIRS,
        errors_logged: 0,
        uar_off: h.uar_off,
        lkey: h.lkey,
        made: Objects::default(),
    };
    match bring_up(&mut e, h, pci) {
        Ok(()) => Ok(e),
        Err(Failed) => {
            close(e, h, pci);
            Err(Failed)
        }
    }
}

/// NIC RX flow table type and the TIR destination type (steering.md 2).
const FT_NIC_RX: u32 = 0x0;
const DEST_TIR: u32 = 2;
const ACTION_FWD_DEST: u32 = 0x4;

fn bring_up(e: &mut Eth, h: &mut Hca, pci: &mut PciIo) -> Result<(), Failed> {
    if e.uar_off < 0x4100 {
        say!("stormnic-mlx5: UAR {} at BAR offset {:#x} overlaps the init segment (HW-CHECK)", h.uar, e.uar_off);
    }

    // The vport (steering.md 5): admin up, the permanent MAC, the minimum
    // inline mode.
    let o = h.simple(pci, op::QUERY_VPORT_STATE, 0, &[])?;
    let (admin, state) = (get(&o, 0x0c, 7, 4), get(&o, 0x0c, 3, 0));
    trace!("  vport: admin state {admin}, state {state}");
    if admin != 1 {
        h.simple(pci, 0x751, 0, &[(0x0c, 1 << 4)])?;
    }
    let i = input(op::QUERY_NIC_VPORT_CONTEXT, 0, 16);
    let mut o = alloc::vec![0u8; 0x10 + 0x100 + 8 * 16];
    h.exec(pci, &i, &mut o)?;
    e.mac.copy_from_slice(&o[0x106..0x10c]);
    let vport_inline = get(&o, 0x10, 26, 24);
    e.vport_mtu = get(&o, 0x34, 15, 0);
    trace!("  vport: permanent MAC {}, MTU {}, min_wqe_inline_mode {vport_inline}", Mac(e.mac), e.vport_mtu);
    if e.mac == [0; 6] {
        alarm!("stormnic-mlx5: the vport has no permanent MAC address");
        return Err(Failed);
    }
    // The SQ's minimum inline mode (datapath.md 4.5): HCA_CAP says whether
    // it is L2 (0), the vport's (1) or not required (2).
    let min_inline = match h.caps.wqe_inline_mode {
        0 => 1,
        1 => vport_inline,
        _ => 0,
    };

    // Own MAC in the unicast list; promiscuous multicast and all (the
    // SNP filters in software; steering.md 5.5, HW-CHECK on delivery).
    let mut i = input(op::MODIFY_NIC_VPORT_CONTEXT, 0, 0x208);
    put32(&mut i, 0x0c, (1 << 2) | (1 << 4));
    put(&mut i, 0x1f0, 30, 29, 0b11);
    put(&mut i, 0x1f0, 26, 24, 0);
    put(&mut i, 0x1f0, 11, 0, 1);
    // MAC layout (steering.md 5.3): 00h[15:0] = mac[47:32], 04h = mac[31:0].
    i[0x202..0x208].copy_from_slice(&e.mac);
    let mut o = [0u8; 16];
    h.exec(pci, &i, &mut o)?;
    if h.caps.vport_group_manager {
        // PRM 12.15 says a PF "must" set its L2 address; harmless if not
        // needed (steering.md 4).
        let mut i = input(0x829, 0, 0x40);
        i[0x22..0x28].copy_from_slice(&e.mac);
        e.made.l2_entry = h.try_exec(pci, &i, &mut o).is_ok();
    }

    // EQ (datapath.md 9): every EQE owned by the hardware, page requests
    // and port changes mapped, never armed.
    for n in 0..1u32 << LOG_EQ {
        e.eq.entry(n).set_u8(0x3f, 1);
    }
    let mut i = input(op::CREATE_EQ, 0, 0x110 + 8 * e.eq.buf.pages);
    put(&mut i, 0x1c, 28, 24, LOG_EQ);
    put(&mut i, 0x1c, 23, 0, h.uar);
    put32(&mut i, 0x5c, (1 << EV_PORT_CHANGE) | (1 << EV_PAGE_REQUEST) | (1 << EV_CQ_ERROR));
    pas(&mut i, 0x110, &e.eq.buf);
    let mut o = [0u8; 16];
    h.exec(pci, &i, &mut o)?;
    e.eq.num = get(&o, 0x08, 7, 0);
    e.made.eq = true;

    // CQs (datapath.md 8.7): every CQE invalid and the hardware's.
    for (cq, log, dbr, made) in [(&mut e.tx_cq, LOG_TX_CQ, DBR_TX_CQ, &mut e.made.tx_cq), (&mut e.rx_cq, LOG_RX_CQ, DBR_RX_CQ, &mut e.made.rx_cq)] {
        for n in 0..1u32 << log {
            cq.entry(n).set_u8(cqe::OP_OWN, cqe::INIT);
        }
        let mut i = input(op::CREATE_CQ, 0, 0x110 + 8 * cq.buf.pages);
        put(&mut i, 0x1c, 28, 24, log);
        put(&mut i, 0x1c, 23, 0, h.uar);
        put(&mut i, 0x24, 7, 0, e.eq.num);
        put64(&mut i, 0x48, e.dbr.dev + dbr as u64);
        pas(&mut i, 0x110, &cq.buf);
        cq.num = create_id(h, pci, &i)?;
        *made = true;
    }

    // TIS (datapath.md 6.1).
    let mut i = input(op::CREATE_TIS, 0, 0xc0);
    put(&mut i, 0x44, 23, 0, h.td);
    e.tis = create_id(h, pci, &i)?;
    e.made.tis = true;

    // SQ (datapath.md 6.4, 7.1), then RST→RDY.
    let mut i = input(op::CREATE_SQ, 0, 0x110 + 8 * e.sq_buf.pages);
    put(&mut i, 0x20, 31, 31, 1); // rlkey
    put(&mut i, 0x20, 28, 28, 1); // flush_in_error_en
    put(&mut i, 0x20, 26, 24, min_inline);
    put(&mut i, 0x28, 23, 0, e.tx_cq.num);
    put(&mut i, 0x40, 31, 16, 1);
    put(&mut i, 0x4c, 23, 0, e.tis);
    put(&mut i, 0x50, 31, 28, 1); // cyclic
    put(&mut i, 0x58, 23, 0, h.pd);
    put(&mut i, 0x5c, 23, 0, h.uar);
    put64(&mut i, 0x60, e.dbr.dev + DBR_SQ as u64);
    put(&mut i, 0x70, 19, 16, 6);
    put(&mut i, 0x70, 4, 0, LOG_SQ);
    pas(&mut i, 0x110, &e.sq_buf);
    e.sqn = create_id(h, pci, &i)?;
    e.made.sq = true;
    modify_queue(h, pci, op::MODIFY_SQ, e.sqn, Q_RST, Q_RDY)?;

    // RQ (datapath.md 6.3), its buffers posted, then RST→RDY.
    let mut i = input(op::CREATE_RQ, 0, 0x110 + 8 * e.rq_buf.pages);
    put(&mut i, 0x20, 31, 31, 1); // rlkey
    put(&mut i, 0x20, 28, 28, 1); // vlan_strip_disable: keep tags for the SNP
    put(&mut i, 0x20, 18, 18, 1); // flush_in_error_en
    put(&mut i, 0x28, 23, 0, e.rx_cq.num);
    put(&mut i, 0x50, 31, 28, 1);
    put(&mut i, 0x58, 23, 0, h.pd);
    put64(&mut i, 0x60, e.dbr.dev + DBR_RQ as u64);
    put(&mut i, 0x70, 19, 16, LOG_RQ_STRIDE);
    put(&mut i, 0x70, 4, 0, LOG_RQ);
    pas(&mut i, 0x110, &e.rq_buf);
    e.rqn = create_id(h, pci, &i)?;
    e.made.rq = true;
    e.start_rq(h, pci)?;

    // Direct TIR, own frames not looped back (datapath.md 6.2, steering.md 7).
    let mut i = input(op::CREATE_TIR, 0, 0x110);
    put(&mut i, 0x3c, 23, 0, e.rqn);
    put(&mut i, 0x44, 23, 0, h.td);
    e.tir = create_id(h, pci, &i)?;
    e.made.tir = true;

    // NIC RX flow table, a match-all group and its entry to the TIR
    // (steering.md 2, 3.2, 8 steps 11–14).
    let mut i = input(op::CREATE_FLOW_TABLE, 0, 0x40);
    put(&mut i, 0x10, 31, 24, FT_NIC_RX);
    put(&mut i, 0x18, 7, 0, 2);
    e.ft = create_id(h, pci, &i)?;
    e.made.ft = true;
    let mut i = input(op::CREATE_FLOW_GROUP, 0, 0x400);
    put(&mut i, 0x10, 31, 24, FT_NIC_RX);
    put(&mut i, 0x14, 23, 0, e.ft);
    e.fg = create_id(h, pci, &i)?;
    e.made.fg = true;
    let mut i = input(op::SET_FLOW_TABLE_ENTRY, 0, 0x348);
    put(&mut i, 0x10, 31, 24, FT_NIC_RX);
    put(&mut i, 0x14, 23, 0, e.ft);
    put32(&mut i, 0x44, e.fg);
    put(&mut i, 0x4c, 15, 0, ACTION_FWD_DEST);
    put(&mut i, 0x50, 23, 0, 1);
    put(&mut i, 0x340, 31, 24, DEST_TIR);
    put(&mut i, 0x340, 23, 0, e.tir);
    h.exec(pci, &i, &mut o)?;
    e.made.fte = true;
    if h.caps.modify_root {
        let mut i = input(op::SET_FLOW_TABLE_ROOT, 0, 0x40);
        put(&mut i, 0x10, 31, 24, FT_NIC_RX);
        put(&mut i, 0x14, 23, 0, e.ft);
        h.exec(pci, &i, &mut o)?;
    }
    trace!(
        "  data path: EQ {} CQs {}/{} TIS {} SQ {} RQ {} TIR {} flow table {} group {}, inline mode {min_inline}",
        e.eq.num, e.tx_cq.num, e.rx_cq.num, e.tis, e.sqn, e.rqn, e.tir, e.ft, e.fg
    );

    set_mtu(e, h, pci);

    // What is plugged in (PDDR module info page, docs/spec/fec.md 3).
    let (o, hi, lo) = pddr::PAGE_SELECT;
    match read_optional(h, pci, pddr::ID, pddr::LEN, &[(o, hi, lo, pddr::MODULE_INFO_PAGE)]) {
        Some(r) => e.module = pddr::module(&r),
        None => trace!("  PDDR module info: not answered"),
    }
    if let Some(m) = &e.module {
        trace!("  module: {m}");
    }

    // The standard FEC for every speed, before the port trains (#8,
    // docs/spec/fec.md 2): PPLM takes effect at link training.
    let changed = set_fec(e, h, pci);

    // Bring the port up if it was administratively down (PAOS, docs/spec/cmd.md 6.21);
    // if it was up already and the FEC changed, take it down and up so it trains
    // again with it (PRM 11.1.2's note on admin fields, PTYS and PPLM alike).
    if let Ok(paos) = read_reg(h, pci, REG_PAOS, 16) {
        let admin = get(&paos, 0, 11, 8);
        trace!("  PAOS: admin {admin}, oper {}", get(&paos, 0, 3, 0));
        let up = admin == 1 || admin == 3;
        if up && changed {
            trace!("  PAOS: down and up again for the FEC");
            let _ = write_reg(h, pci, REG_PAOS, &paos_admin(2));
        }
        if !up || changed {
            let _ = write_reg(h, pci, REG_PAOS, &paos_admin(1));
            if let Ok(p) = read_reg(h, pci, REG_PAOS, 16) {
                trace!("  PAOS after: admin {}, oper {}", get(&p, 0, 11, 8), get(&p, 0, 3, 0));
            }
        }
    }
    Ok(())
}

/// Let the port and the vport pass a jumbo packet (#7, docs/spec/cmd.md
/// 6.21), and nothing the receive buffers cannot hold. Neither is needed for
/// ordinary frames, so a refusal is a trace line and `settle_mtu` offers
/// what the port passes as it is.
fn set_mtu(e: &mut Eth, h: &mut Hca, pci: &mut PciIo) {
    let Some(r) = read_optional(h, pci, mtu::ID, mtu::LEN, &[]) else {
        trace!("  PMTU: not answered");
        return;
    };
    let mut port = mtu::Port::read(&r);
    trace!("  PMTU: max {}, admin {}, oper {}", port.max, port.admin, port.oper);
    if let Some(want) = port.wanted(RX_BUF as u32) {
        let mut d = [0u8; mtu::LEN];
        put(&mut d, 0, 23, 16, LOCAL_PORT);
        put(&mut d, 0x08, 31, 16, want);
        let ok = write_optional(h, pci, mtu::ID, &d);
        trace!("  PMTU: admin {want} {}", if ok { "set" } else { "refused" });
        if let Some(r) = read_optional(h, pci, mtu::ID, mtu::LEN, &[]) {
            port = mtu::Port::read(&r);
        }
    }
    if let Some(want) = mtu::vport_wanted(e.vport_mtu, &port) {
        // field_select bit 6, mtu at 124h (steering.md 5.5).
        let mut i = input(op::MODIFY_NIC_VPORT_CONTEXT, 0, 0x208);
        put32(&mut i, 0x0c, 1 << 6);
        put(&mut i, 0x124, 15, 0, want);
        let mut o = [0u8; 16];
        let ok = h.try_exec(pci, &i, &mut o).is_ok();
        trace!("  vport: MTU {want} {}", if ok { "set" } else { "refused" });
        if ok {
            e.vport_mtu = want;
        }
    }
}

fn fail(e: &mut Eth, why: String) {
    alarm!("stormnic-mlx5: port {LOCAL_PORT}: FEC FAILED: {why}");
    e.fec = Fec::Failed(why);
}

/// A PAOS write of admin_status with ase (PRM Table 110).
fn paos_admin(admin: u32) -> [u8; 16] {
    let mut d = [0u8; 16];
    put(&mut d, 0, 23, 16, LOCAL_PORT);
    put(&mut d, 0, 11, 8, admin);
    put(&mut d, 4, 31, 31, 1);
    d
}

/// Set each speed's standard FEC in PPLM (read-modify-write) and read it
/// back. True if PPLM changed. A refused access is loud (alarm!, with the
/// trace) and kept for the line; whether the port's own speed holds its
/// standard is judged after the link wait (`Eth::fec`, #22).
fn set_fec(e: &mut Eth, h: &mut Hca, pci: &mut PciIo) -> bool {
    if let Ok(p) = read_reg(h, pci, REG_PTYS, 64) {
        e.modes = layout::Modes::read(&p);
    }
    let speed = layout::media(&e.modes, false, e.module()).map_or("", |m| m.field);
    if pplm::for_speed(speed).is_none() {
        trace!("  FEC: no PPLM field for {speed:?}; its standard is none");
        return false;
    }
    let Ok(mut reg) = read_reg(h, pci, pplm::ID, pplm::LEN) else {
        fail(e, "PPLM read refused".into());
        return false;
    };
    // The 100G field's standard follows the medium (#28).
    let long_reach = layout::long_reach(&e.modes, e.module());
    for s in pplm::speeds(long_reach) {
        let (o, hi, lo) = s.cap;
        let cap = get(&reg, o, hi, lo);
        if cap != 0 {
            trace!("  PPLM {}: cap {cap:#x}, admin {:#x}, standard {}", s.name, pplm::admin(&reg, s), s.fec);
        }
    }
    let changed = pplm::apply(&mut reg, long_reach);
    if changed {
        put(&mut reg, 0, 23, 16, LOCAL_PORT);
        if write_reg(h, pci, pplm::ID, &reg).is_err() {
            fail(e, "PPLM write refused".into());
            return false;
        }
        match read_reg(h, pci, pplm::ID, pplm::LEN) {
            Ok(r) => reg = r,
            Err(_) => {
                fail(e, "PPLM read-back refused".into());
                return true;
            }
        }
    }
    for s in pplm::speeds(long_reach).filter(|s| pplm::offered(&reg, s)) {
        trace!("  FEC: {} admin {:#x}, standard {} ({})", s.name, pplm::admin(&reg, s), s.fec, if changed { "set" } else { "already" });
    }
    changed
}

/// Destroy the data path's objects (steering.md 8, teardown) and free its
/// memory. Memory of an object the device would not destroy is kept.
pub fn close(e: Eth, h: &mut Hca, pci: &mut PciIo) {
    let m = &e.made;
    let mut ok = !h.cmdq.stuck();
    if m.fte {
        let mut i = input(op::DELETE_FLOW_TABLE_ENTRY, 0, 0x40);
        put(&mut i, 0x10, 31, 24, FT_NIC_RX);
        put(&mut i, 0x14, 23, 0, e.ft);
        let mut o = [0u8; 16];
        ok &= h.exec(pci, &i, &mut o).is_ok();
    }
    if m.fg {
        let mut i = input(op::DESTROY_FLOW_GROUP, 0, 0x40);
        put(&mut i, 0x10, 31, 24, FT_NIC_RX);
        put(&mut i, 0x14, 23, 0, e.ft);
        put32(&mut i, 0x18, e.fg);
        let mut o = [0u8; 16];
        ok &= h.exec(pci, &i, &mut o).is_ok();
    }
    if m.ft {
        let mut i = input(op::DESTROY_FLOW_TABLE, 0, 0x40);
        put(&mut i, 0x10, 31, 24, FT_NIC_RX);
        put(&mut i, 0x14, 23, 0, e.ft);
        let mut o = [0u8; 16];
        ok &= h.exec(pci, &i, &mut o).is_ok();
    }
    if m.tir {
        ok &= destroy(h, pci, op::DESTROY_TIR, e.tir);
    }
    if m.rq {
        ok &= destroy(h, pci, op::DESTROY_RQ, e.rqn);
    }
    if m.sq {
        ok &= destroy(h, pci, op::DESTROY_SQ, e.sqn);
    }
    if m.tis {
        ok &= destroy(h, pci, op::DESTROY_TIS, e.tis);
    }
    if m.rx_cq {
        ok &= destroy(h, pci, op::DESTROY_CQ, e.rx_cq.num);
    }
    if m.tx_cq {
        ok &= destroy(h, pci, op::DESTROY_CQ, e.tx_cq.num);
    }
    if m.eq {
        ok &= destroy(h, pci, op::DESTROY_EQ, e.eq.num);
    }
    if m.l2_entry {
        let _ = h.simple(pci, 0x82b, 0, &[]);
    }
    if ok {
        // SAFETY: every object using these buffers is destroyed.
        unsafe {
            for b in [e.dbr, e.eq.buf, e.tx_cq.buf, e.rx_cq.buf, e.sq_buf, e.tx_bufs, e.rq_buf, e.rx_bufs] {
                b.free(pci);
            }
        }
    } else {
        say!("stormnic-mlx5: data path not fully destroyed; its memory stays allocated");
        core::mem::forget(e);
    }
}

