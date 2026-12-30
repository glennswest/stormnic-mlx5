//! Device structure layouts and the arithmetic on them, with no UEFI in it,
//! so `test/layout.rs` runs it on the host. Every structure is a list of
//! big-endian dwords whose bits the PRM numbers 31..0 within the dword; a
//! field is named here by the byte offset of its dword and its bit range,
//! exactly as the PRM's "Field Descriptions" tables give them.

/// Write `v` into bits `hi..=lo` of the big-endian dword at byte `off`.
pub fn put(b: &mut [u8], off: usize, hi: u32, lo: u32, v: u32) {
    let width = hi - lo + 1;
    let mask = if width == 32 { u32::MAX } else { ((1u32 << width) - 1) << lo };
    let d = u32::from_be_bytes(b[off..off + 4].try_into().unwrap());
    let d = (d & !mask) | ((v << lo) & mask);
    b[off..off + 4].copy_from_slice(&d.to_be_bytes());
}

/// Bits `hi..=lo` of the big-endian dword at byte `off`.
pub fn get(b: &[u8], off: usize, hi: u32, lo: u32) -> u32 {
    let width = hi - lo + 1;
    let d = u32::from_be_bytes(b[off..off + 4].try_into().unwrap());
    if width == 32 {
        d
    } else {
        (d >> lo) & ((1u32 << width) - 1)
    }
}

/// A whole dword.
pub fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_be_bytes());
}

/// A 64-bit value split over two dwords, high first (PRM addresses).
pub fn put64(b: &mut [u8], off: usize, v: u64) {
    b[off..off + 8].copy_from_slice(&v.to_be_bytes());
}

/// A command input's header (PRM Table 99/100): opcode in 00h 31:16,
/// op_mod in 04h 15:0.
pub fn header(b: &mut [u8], opcode: u16, op_mod: u16) {
    put(b, 0x00, 31, 16, u32::from(opcode));
    put(b, 0x04, 15, 0, u32::from(op_mod));
}

/// Command queue entry (PRM Table 95/96), byte offsets.
pub mod entry {
    pub const SIZE: usize = 0x40;
    /// 00h 31:24.
    pub const TYPE: usize = 0x00;
    pub const TYPE_PCIE: u8 = 0x7;
    pub const IN_LEN: usize = 0x04;
    /// 08h–0Fh; bits 8:0 of the low dword are reserved (512-byte aligned).
    pub const IN_PTR: usize = 0x08;
    pub const IN_INLINE: usize = 0x10;
    pub const OUT_INLINE: usize = 0x20;
    pub const OUT_PTR: usize = 0x30;
    pub const OUT_LEN: usize = 0x38;
    /// 3Ch 31:24 token, 23:16 signature, 7:1 status, 0 ownership.
    pub const TOKEN: usize = 0x3c;
    pub const SIG: usize = 0x3d;
    pub const STATUS_OWN: usize = 0x3f;
}

/// Command interface mailbox block (PRM Table 97/98), byte offsets.
pub mod mbox {
    /// Data bytes per block (00h–1FFh).
    pub const DATA: usize = 0x200;
    /// The whole block, data and control.
    pub const SIZE: usize = 0x240;
    /// 230h–237h; bits 9:0 of the low dword reserved (1 KiB aligned).
    pub const NEXT: usize = 0x230;
    pub const BLOCK_NUM: usize = 0x238;
    /// 23Ch 23:16 token, 15:8 ctrl_signature, 7:0 signature.
    pub const TOKEN: usize = 0x23d;
    pub const CTRL_SIG: usize = 0x23e;
    pub const SIG: usize = 0x23f;
}

/// Signatures (PRM 7.14.1.1.1): a byte that makes the bytewise XOR of the
/// range, signature included, 0xFF. They are checked only when
/// `cmdif_checksum` is enabled (PRM 12.3.3.1); they are always computed.
pub mod sig {
    use super::{entry, mbox};

    fn xor(b: &[u8]) -> u8 {
        b.iter().fold(0, |a, &x| a ^ x)
    }

    /// The entry's signature, from its 64 bytes with the signature 0.
    pub fn entry(e: &[u8; entry::SIZE]) -> u8 {
        let mut e = *e;
        e[entry::SIG] = 0;
        !xor(&e)
    }

    /// A mailbox block's (ctrl_signature, signature), from the block with
    /// both 0. The control part is 200h–23Fh; its reserved bytes are 0, so
    /// the PRM's two descriptions of the range (7.14.1.1.1, Table 98) agree.
    pub fn mailbox(b: &[u8; mbox::SIZE]) -> (u8, u8) {
        let mut b = *b;
        b[mbox::CTRL_SIG] = 0;
        b[mbox::SIG] = 0;
        let ctrl = !xor(&b[mbox::DATA..]);
        b[mbox::CTRL_SIG] = ctrl;
        (ctrl, !xor(&b))
    }
}

/// Command opcodes (PRM Table 127).
pub mod op {
    pub const QUERY_HCA_CAP: u16 = 0x100;
    pub const INIT_HCA: u16 = 0x102;
    pub const TEARDOWN_HCA: u16 = 0x103;
    pub const ENABLE_HCA: u16 = 0x104;
    pub const DISABLE_HCA: u16 = 0x105;
    pub const QUERY_PAGES: u16 = 0x107;
    pub const MANAGE_PAGES: u16 = 0x108;
    pub const SET_HCA_CAP: u16 = 0x109;
    pub const QUERY_ISSI: u16 = 0x10a;
    pub const SET_ISSI: u16 = 0x10b;
    pub const CREATE_MKEY: u16 = 0x200;
    pub const DESTROY_MKEY: u16 = 0x202;
    pub const QUERY_SPECIAL_CONTEXTS: u16 = 0x203;
    pub const CREATE_EQ: u16 = 0x301;
    pub const DESTROY_EQ: u16 = 0x302;
    pub const CREATE_CQ: u16 = 0x400;
    pub const DESTROY_CQ: u16 = 0x401;
    pub const QUERY_VPORT_STATE: u16 = 0x750;
    pub const QUERY_NIC_VPORT_CONTEXT: u16 = 0x754;
    pub const MODIFY_NIC_VPORT_CONTEXT: u16 = 0x755;
    pub const ALLOC_PD: u16 = 0x800;
    pub const DEALLOC_PD: u16 = 0x801;
    pub const ALLOC_UAR: u16 = 0x802;
    pub const DEALLOC_UAR: u16 = 0x803;
    pub const ACCESS_REG: u16 = 0x805;
    pub const ALLOC_TRANSPORT_DOMAIN: u16 = 0x816;
    pub const DEALLOC_TRANSPORT_DOMAIN: u16 = 0x817;
    pub const CREATE_TIR: u16 = 0x900;
    pub const DESTROY_TIR: u16 = 0x902;
    pub const CREATE_SQ: u16 = 0x904;
    pub const MODIFY_SQ: u16 = 0x905;
    pub const DESTROY_SQ: u16 = 0x906;
    pub const CREATE_RQ: u16 = 0x908;
    pub const MODIFY_RQ: u16 = 0x909;
    pub const DESTROY_RQ: u16 = 0x90a;
    pub const CREATE_TIS: u16 = 0x912;
    pub const DESTROY_TIS: u16 = 0x914;
    pub const SET_FLOW_TABLE_ROOT: u16 = 0x92f;
    pub const CREATE_FLOW_TABLE: u16 = 0x930;
    pub const DESTROY_FLOW_TABLE: u16 = 0x931;
    pub const CREATE_FLOW_GROUP: u16 = 0x933;
    pub const DESTROY_FLOW_GROUP: u16 = 0x934;
    pub const SET_FLOW_TABLE_ENTRY: u16 = 0x936;
    pub const DELETE_FLOW_TABLE_ENTRY: u16 = 0x938;
}

/// The name of an opcode, for the log.
pub fn op_name(opcode: u16) -> &'static str {
    match opcode {
        op::QUERY_HCA_CAP => "QUERY_HCA_CAP",
        op::INIT_HCA => "INIT_HCA",
        op::TEARDOWN_HCA => "TEARDOWN_HCA",
        op::ENABLE_HCA => "ENABLE_HCA",
        op::DISABLE_HCA => "DISABLE_HCA",
        op::QUERY_PAGES => "QUERY_PAGES",
        op::MANAGE_PAGES => "MANAGE_PAGES",
        op::SET_HCA_CAP => "SET_HCA_CAP",
        op::QUERY_ISSI => "QUERY_ISSI",
        op::SET_ISSI => "SET_ISSI",
        op::CREATE_MKEY => "CREATE_MKEY",
        op::DESTROY_MKEY => "DESTROY_MKEY",
        op::QUERY_SPECIAL_CONTEXTS => "QUERY_SPECIAL_CONTEXTS",
        op::CREATE_EQ => "CREATE_EQ",
        op::DESTROY_EQ => "DESTROY_EQ",
        op::CREATE_CQ => "CREATE_CQ",
        op::DESTROY_CQ => "DESTROY_CQ",
        op::QUERY_VPORT_STATE => "QUERY_VPORT_STATE",
        op::QUERY_NIC_VPORT_CONTEXT => "QUERY_NIC_VPORT_CONTEXT",
        op::MODIFY_NIC_VPORT_CONTEXT => "MODIFY_NIC_VPORT_CONTEXT",
        op::ALLOC_PD => "ALLOC_PD",
        op::DEALLOC_PD => "DEALLOC_PD",
        op::ALLOC_UAR => "ALLOC_UAR",
        op::DEALLOC_UAR => "DEALLOC_UAR",
        op::ACCESS_REG => "ACCESS_REG",
        op::ALLOC_TRANSPORT_DOMAIN => "ALLOC_TRANSPORT_DOMAIN",
        op::DEALLOC_TRANSPORT_DOMAIN => "DEALLOC_TRANSPORT_DOMAIN",
        op::CREATE_TIR => "CREATE_TIR",
        op::DESTROY_TIR => "DESTROY_TIR",
        op::CREATE_SQ => "CREATE_SQ",
        op::MODIFY_SQ => "MODIFY_SQ",
        op::DESTROY_SQ => "DESTROY_SQ",
        op::CREATE_RQ => "CREATE_RQ",
        op::MODIFY_RQ => "MODIFY_RQ",
        op::DESTROY_RQ => "DESTROY_RQ",
        op::CREATE_TIS => "CREATE_TIS",
        op::DESTROY_TIS => "DESTROY_TIS",
        op::SET_FLOW_TABLE_ROOT => "SET_FLOW_TABLE_ROOT",
        op::CREATE_FLOW_TABLE => "CREATE_FLOW_TABLE",
        op::DESTROY_FLOW_TABLE => "DESTROY_FLOW_TABLE",
        op::CREATE_FLOW_GROUP => "CREATE_FLOW_GROUP",
        op::DESTROY_FLOW_GROUP => "DESTROY_FLOW_GROUP",
        op::SET_FLOW_TABLE_ENTRY => "SET_FLOW_TABLE_ENTRY",
        op::DELETE_FLOW_TABLE_ENTRY => "DELETE_FLOW_TABLE_ENTRY",
        _ => "?",
    }
}

/// Command delivery status (PRM Table 96, 3Ch 7:1).
pub fn delivery_name(s: u8) -> &'static str {
    match s {
        0x0 => "no error",
        0x1 => "signature error",
        0x2 => "token error",
        0x3 => "bad block number",
        0x4 => "bad output pointer",
        0x5 => "bad input pointer",
        0x6 => "internal error",
        0x7 => "input length error",
        0x8 => "output length error",
        0x9 => "reserved not zero",
        0x10 => "bad command type",
        _ => "?",
    }
}

/// Command return status (PRM Table 128).
pub fn status_name(s: u8) -> &'static str {
    match s {
        0x00 => "OK",
        0x01 => "INTERNAL_ERR",
        0x02 => "BAD_OP",
        0x03 => "BAD_PARAM",
        0x04 => "BAD_SYS_STATE",
        0x05 => "BAD_RESOURCE",
        0x06 => "RESOURCE_BUSY",
        0x08 => "EXCEED_LIM",
        0x09 => "BAD_RES_STATE",
        0x0a => "BAD_INDEX",
        0x0f => "NO_RESOURCES",
        0x10 => "BAD_RESOURCE_STATE",
        0x40 => "BAD_SIZE",
        0x50 => "BAD_INPUT_LEN",
        0x51 => "BAD_OUTPUT_LEN",
        _ => "?",
    }
}

/// Health syndrome (PRM Table 8, 1010h 31:24).
pub fn health_name(s: u8) -> &'static str {
    match s {
        0x0 => "none",
        0x1 => "FW_INTERNAL_ERR",
        0x7 => "DEAD_IRISC",
        0x8 => "HW_FATAL_ERR",
        0x9 => "FW_CRC_ERR",
        0xa => "ICM_FETCH_PCI_ERR",
        0xb => "ICM_PAGE_ERR",
        0xc => "ASYNCHRONOUS_EQ_BUF_OVERRUN",
        0xd => "EQ_IN_ERR",
        0xe => "EQ_INV",
        0xf => "FFSER_ERR",
        0x10 => "HIGH_TEMP_ERR",
        _ => "?",
    }
}

/// Send WQEs (docs/spec/datapath.md 4; PRM 7.4.4.1, Tables 25–28, 38).
pub mod wqe {
    use super::put;

    /// Send WQE basic block (PRM 7.4.1.1).
    pub const WQEBB: usize = 64;
    /// Largest WQE built: 2 WQEBBs.
    pub const MAX: usize = 2 * WQEBB;
    /// Bytes inlined in the Ethernet segment, at most: what fits in a
    /// 2-WQEBB WQE beside the control, Ethernet and pointer segments
    /// (2 + 5 octowords). Enough for the L2, IP and TCP/UDP headers of an
    /// ordinary frame, so every `min_wqe_inline_mode` up to TCP/UDP is met.
    pub const INLINE_MAX: usize = 2 + 5 * 16;
    pub const OPCODE_SEND: u32 = 0x0a;
    /// Ctrl 08h bits 3:2: CQE on every completion.
    const CE_ALWAYS: u32 = 0b10;

    /// Build the send WQE for `frame` at WQE index `index` of SQ `sqn` into
    /// `w`: the first `INLINE_MAX` bytes (or the whole frame) inline, the
    /// rest by pointer at `addr + inlined` with `lkey`. Returns the WQE's
    /// size in WQEBBs. `w` is zeroed first.
    pub fn send(w: &mut [u8; MAX], index: u16, sqn: u32, frame: &[u8], lkey: u32, addr: u64) -> usize {
        *w = [0; MAX];
        let n = frame.len().min(INLINE_MAX);
        // Ethernet segment at 10h: inline_header_size 0Ch 25:16, then the
        // inline bytes from segment byte 0Eh on.
        put(w, 0x1c, 25, 16, n as u32);
        w[0x1e..0x1e + n].copy_from_slice(&frame[..n]);
        let eth_octowords = 1 + n.saturating_sub(2).div_ceil(16);
        let mut ds = 1 + eth_octowords;
        let rest = frame.len() - n;
        if rest > 0 {
            let at = 16 * ds;
            put(w, at, 30, 0, rest as u32);
            put(w, at + 4, 31, 0, lkey);
            super::put64(w, at + 8, addr + n as u64);
            ds += 1;
        }
        // Control segment at 00h.
        put(w, 0x00, 23, 8, u32::from(index));
        put(w, 0x00, 7, 0, OPCODE_SEND);
        put(w, 0x04, 31, 8, sqn);
        put(w, 0x04, 5, 0, ds as u32);
        put(w, 0x08, 3, 2, CE_ALWAYS);
        ds.div_ceil(4)
    }
}

/// CQE and EQE fields (docs/spec/datapath.md 8, 9; PRM Tables 67, 77).
pub mod cqe {
    pub const SIZE: usize = 64;
    /// Byte 3Fh: opcode 7:4, cqe_format 3:2, se 1, owner 0.
    pub const OP_OWN: usize = 0x3f;
    /// The value every CQE starts with: opcode invalid (0xF), owner HW (1).
    pub const INIT: u8 = 0xf1;
    pub const OP_REQ: u8 = 0x0;
    pub const OP_RESP_SEND: u8 = 0x2;
    pub const OP_REQ_ERR: u8 = 0xd;
    pub const OP_RESP_ERR: u8 = 0xe;
    pub const OP_INVALID: u8 = 0xf;
    pub const BYTE_CNT: usize = 0x2c;
    /// 3Ch 31:16.
    pub const WQE_COUNTER: usize = 0x3c;
    /// Error CQE 34h: vendor syndrome 15:8, syndrome 7:0.
    pub const ERR_SYNDROME: usize = 0x37;
    pub const ERR_VENDOR: usize = 0x36;
    /// Work_Request_Flushed: the WQE was in a queue already in error.
    pub const SYNDROME_FLUSHED: u8 = 0x5;

    /// Is the entry the consumer counter `cc` points at software's?
    /// (PRM 7.12.3.1: owner equals the counter's wrap bit; an invalid
    /// opcode is never software's.)
    pub fn ready(op_own: u8, cc: u32, log_size: u32) -> bool {
        let owner = u32::from(op_own & 1);
        owner == (cc >> log_size) & 1 && op_own >> 4 != OP_INVALID
    }

    /// The same for an EQE, which has no opcode (PRM 7.13.2.1).
    pub fn eqe_ready(owner_byte: u8, cc: u32, log_size: u32) -> bool {
        u32::from(owner_byte & 1) == (cc >> log_size) & 1
    }
}

/// The IEEE 802.3 standard FEC for a media and speed (owner, 2026-11-14;
/// #8): no configuration, the driver picks it from what the port runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fec {
    /// 1G, 10G and 40G: no FEC.
    None,
    /// RS(528,514) "Clause 91" FEC: 25G (802.3by), 50G NRZ and 100G NRZ
    /// (802.3bj/bm). PAM4 media would take RS(544,514); PRM Rev 0.40 names
    /// no PAM4 protocol, so only `EXT_PROTOS` has such rows.
    Rs,
    /// RS(544,514), plain or interleaved: every PAM4 speed (802.3bs, 802.3cd,
    /// 802.3ck).
    Rs544,
}

impl Fec {
    pub fn name(self) -> &'static str {
        match self {
            Fec::None => "none",
            Fec::Rs => "rs",
            Fec::Rs544 => "rs-544",
        }
    }
}

/// One Ethernet protocol bit of PTYS `eth_proto_capability` / `_admin` /
/// `_oper` (PRM 11.1.2, Table 108).
#[derive(Debug, PartialEq, Eq)]
pub struct Proto {
    pub bit: u32,
    pub media: &'static str,
    pub speed: &'static str,
    /// The PPLM speed field it takes its FEC from (`pplm::for_speed`).
    pub field: &'static str,
    pub mbps: u32,
    pub fec: Fec,
}

const fn p(bit: u32, media: &'static str, speed: &'static str, mbps: u32, fec: Fec) -> Proto {
    Proto { bit, media, speed, field: speed, mbps, fec }
}

const fn pam4(bit: u32, media: &'static str, speed: &'static str, field: &'static str, mbps: u32) -> Proto {
    Proto { bit, media, speed, field, mbps, fec: Fec::Rs544 }
}

/// The PPLM field name of 100GBASE-LR4/ER4 (`pplm::LONG_REACH`): the 100G
/// field, with no FEC as its standard.
pub const LR4_FIELD: &str = "100g-lr4";

/// A protocol with no PPLM field: a BASE-T PHY has its own coding (10GBASE-T
/// its LDPC), so there is nothing to set and the standard here is none.
const fn copper_t(bit: u32, media: &'static str, speed: &'static str, mbps: u32) -> Proto {
    Proto { bit, media, speed, field: "", mbps, fec: Fec::None }
}

/// PRM Table 108, highest speed first, with each media's standard FEC. Bits
/// 9, 10 and 23 to 26 are reserved in Rev 0.40 and come from the adb
/// (`ptys_reg_ext`, `eth_proto_capability`; #28, docs/spec/fec.md 5).
pub const PROTOS: &[Proto] = &[
    p(22, "100GBASE-KR4", "100g", 100_000, Fec::Rs),
    p(21, "100GBASE-SR4", "100g", 100_000, Fec::Rs),
    p(20, "100GBASE-CR4", "100g", 100_000, Fec::Rs),
    // After the media whose standard is RS: `media` relies on it.
    Proto { bit: 23, media: "100GBASE-LR4/ER4", speed: "100g", field: LR4_FIELD, mbps: 100_000, fec: Fec::None },
    p(31, "50GBASE-KR2", "50g", 50_000, Fec::Rs),
    p(30, "50GBASE-CR2", "50g", 50_000, Fec::Rs),
    p(18, "50GBASE-SR2", "50g", 50_000, Fec::Rs),
    p(16, "40GBASE-LR4/ER4", "40g", 40_000, Fec::None),
    p(15, "40GBASE-SR4", "40g", 40_000, Fec::None),
    p(7, "40GBASE-KR4", "40g", 40_000, Fec::None),
    p(6, "40GBASE-CR4", "40g", 40_000, Fec::None),
    p(29, "25GBASE-SR", "25g", 25_000, Fec::Rs),
    p(28, "25GBASE-KR", "25g", 25_000, Fec::Rs),
    p(27, "25GBASE-CR", "25g", 25_000, Fec::Rs),
    p(14, "10GBASE-ER/LR", "10g", 10_000, Fec::None),
    p(13, "10GBASE-SR", "10g", 10_000, Fec::None),
    p(12, "10GBASE-CR", "10g", 10_000, Fec::None),
    p(4, "10GBASE-KR", "10g", 10_000, Fec::None),
    p(3, "10GBASE-KX4", "10g", 10_000, Fec::None),
    p(2, "10GBASE-CX4", "10g", 10_000, Fec::None),
    copper_t(26, "10GBASE-T", "10g", 10_000),
    p(1, "1000BASE-KX", "1g", 1_000, Fec::None),
    p(0, "SGMII", "1g", 1_000, Fec::None),
    copper_t(25, "1000BASE-T", "1g", 1_000),
    copper_t(24, "100BASE-TX", "100m", 100),
    p(9, "SGMII-100M", "100m", 100, Fec::None),
    copper_t(10, "10BASE-T", "10m", 10),
];

/// The extended protocols, PTYS `ext_eth_proto_capability` / `_oper` (adb,
/// `ptys_reg_ext`), highest speed first: what a ConnectX-6 or later runs
/// above the Table 108 speeds (#9, docs/spec/fec.md 4). A bit names the
/// lanes, not the medium: an optical 200G port has the same bit as a copper
/// one.
pub const EXT_PROTOS: &[Proto] = &[
    pam4(23, "1.6TAUI-8/1.6TBASE-CR8/KR8", "1600g", "1600g-pam4x8", 1_600_000),
    pam4(19, "800GAUI-8/800GBASE-CR8/KR8", "800g", "800g-pam4x8", 800_000),
    pam4(20, "800GAUI-4/800GBASE-CR4/KR4", "800g", "800g-pam4x4", 800_000),
    pam4(15, "400GAUI-8/400GBASE-CR8", "400g", "400g-pam4x8", 400_000),
    pam4(16, "400GAUI-4/400GBASE-CR4", "400g", "400g-pam4x4", 400_000),
    pam4(17, "400GAUI-2/400GBASE-CR2/KR2", "400g", "400g-pam4x2", 400_000),
    pam4(12, "200GAUI-4/200GBASE-CR4/KR4", "200g", "200g-pam4x4", 200_000),
    pam4(13, "200GAUI-2/200GBASE-CR2/KR2", "200g", "200g-pam4x2", 200_000),
    pam4(14, "200GAUI-1/200GBASE-CR1/KR1", "200g", "200g-pam4x1", 200_000),
    p(9, "CAUI-4/100GBASE-CR4/KR4", "100g", 100_000, Fec::Rs),
    pam4(10, "100GAUI-2/100GBASE-CR2/KR2", "100g", "100g-pam4x2", 100_000),
    pam4(11, "100GAUI-1/100GBASE-CR/KR", "100g", "100g-pam4x1", 100_000),
    p(7, "50GAUI-2/50GBASE-CR2/KR2", "50g", 50_000, Fec::Rs),
    pam4(8, "50GAUI-1/50GBASE-CR/KR", "50g", "50g-pam4", 50_000),
    p(5, "XLAUI-4/XLPPI-4", "40g", 40_000, Fec::None),
    p(6, "25GAUI-1/25GBASE-CR/KR", "25g", 25_000, Fec::Rs),
    p(4, "XFI/XAUI-1", "10g", 10_000, Fec::None),
    p(3, "5GBASE-R", "5g", 5_000, Fec::None),
    p(1, "1000BASE-X/SGMII", "1g", 1_000, Fec::None),
    p(0, "SGMII-100M", "100m", 100, Fec::None),
    p(31, "SGMII-10M", "10m", 10, Fec::None),
];

/// The protocols of a mask at its highest speed, in `table`'s order.
fn fastest_in(table: &'static [Proto], mask: u32) -> impl Iterator<Item = &'static Proto> {
    let top = table.iter().find(|p| mask & (1 << p.bit) != 0).map_or(0, |p| p.mbps);
    table.iter().filter(move |p| top != 0 && p.mbps == top && mask & (1 << p.bit) != 0)
}

/// What PTYS says a port can run and runs: the Table 108 masks and the
/// extended ones (0 on a card without them).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Modes {
    /// `eth_proto_capability`, 0Ch, and `eth_proto_oper`, 24h.
    pub cap: u32,
    pub oper: u32,
    /// `ext_eth_proto_capability`, 08h, and `ext_eth_proto_oper`, 20h.
    pub ext_cap: u32,
    pub ext_oper: u32,
}

impl Modes {
    /// From a PTYS read (at least 28h bytes).
    pub fn read(r: &[u8]) -> Modes {
        let d = |off| get(r, off, 31, 0);
        Modes { cap: d(0x0c), oper: d(0x24), ext_cap: d(0x08), ext_oper: d(0x20) }
    }
}

/// What the port runs, or (with no link) the fastest it can: its media, the
/// speed and that media's standard FEC. With several media at the top speed
/// (a capability mask), they are named together, e.g. `25GBASE-SR/KR/CR`;
/// they share the speed's standard FEC (`media` leaves out one that does not).
pub struct Media {
    pub media: [&'static str; 8],
    pub count: usize,
    pub speed: &'static str,
    /// The PPLM speed field.
    pub field: &'static str,
    pub fec: Fec,
    /// From `eth_proto_oper` (the link), not the capability.
    pub running: bool,
}

/// The Table 108 masks name what they can, so a ConnectX-4 or 5 reads as it
/// always has; the extended ones name a link those do not, and a capability
/// faster than theirs.
///
/// 100G on four NRZ lanes has two standards: RS for SR4/CR4/KR4, none for
/// LR4/ER4 (#28). There the module decides, when its compliance code names
/// one (`pddr::Module::optic_100g`): it is known before the port trains, and
/// the extended mask does not name the medium at all. With no such code it is
/// the bit of the link, and of a capability the media that share RS.
pub fn media(modes: &Modes, up: bool, module: Option<&pddr::Module>) -> Option<Media> {
    let top = |table, mask| fastest_in(table, mask).next().map_or(0, |p| p.mbps);
    let (table, mask, running) = if up && top(PROTOS, modes.oper) != 0 {
        (PROTOS, modes.oper, true)
    } else if up && top(EXT_PROTOS, modes.ext_oper) != 0 {
        (EXT_PROTOS, modes.ext_oper, true)
    } else if top(EXT_PROTOS, modes.ext_cap) > top(PROTOS, modes.cap) {
        (EXT_PROTOS, modes.ext_cap, false)
    } else {
        (PROTOS, modes.cap, false)
    };
    let first = fastest_in(table, mask).next()?;
    let mut m = Media { media: [""; 8], count: 0, speed: "", field: "", fec: Fec::None, running };
    let four_nrz = first.field == "100g" || first.field == LR4_FIELD;
    if let Some((name, fec)) = module.filter(|_| four_nrz).and_then(|m| m.optic_100g()) {
        m.media[0] = name;
        m.count = 1;
        m.speed = first.speed;
        m.field = if fec == Fec::None { LR4_FIELD } else { "100g" };
        m.fec = fec;
        return Some(m);
    }
    for p in fastest_in(table, mask).filter(|p| p.field != LR4_FIELD || first.field == LR4_FIELD) {
        if m.count == 0 {
            m.speed = p.speed;
            m.field = p.field;
            m.fec = p.fec;
        }
        if m.count < m.media.len() {
            m.media[m.count] = p.media;
            m.count += 1;
        }
    }
    Some(m)
}

/// Is no FEC the 100G field's standard on this port (#28): the module is an
/// LR4 or ER4 one, whatever else the port can run, or PTYS names no other
/// medium?
pub fn long_reach(modes: &Modes, module: Option<&pddr::Module>) -> bool {
    match module.and_then(|m| m.optic_100g()) {
        Some((_, fec)) => fec == Fec::None,
        None => media(modes, false, module).is_some_and(|m| m.field == LR4_FIELD),
    }
}

impl core::fmt::Display for Media {
    /// `25GBASE-SR`, or `25GBASE-SR/KR/CR`: the first name whole, the
    /// others by their suffix after `BASE-`.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for (i, n) in self.media[..self.count].iter().enumerate() {
            if i == 0 {
                f.write_str(n)?;
            } else {
                f.write_str("/")?;
                f.write_str(n.split_once("BASE-").map_or(n, |(_, s)| s))?;
            }
        }
        Ok(())
    }
}

/// PPLM, Port Phy Link Mode (register 0x5023): the FEC override per speed.
/// Mellanox's PRM register database as published in mstflint,
/// `tools_layouts/adb/prm/hca/ext/register_access_table.adb`, node
/// `pplm_reg_ext` (source_doc `NIC_PRM_internal` 0.0.65j; docs/spec/fec.md).
/// An adb offset `0xB.b` is byte B, bit b from the LSB of that big-endian
/// dword, checked against PRM Rev 0.40 Tables 108/110 (docs/spec/fec.md 1).
pub mod pplm {
    use super::{get, put};

    pub const ID: u32 = 0x5023;
    /// `pplm_reg_ext` size 0x80.
    pub const LEN: usize = 0x80;
    /// `fec_mode_active`, 0xC.0, 24 bits.
    pub const ACTIVE: (usize, u32, u32) = (0x0c, 23, 0);

    /// One speed's `fec_override_cap_*` / `fec_override_admin_*` pair: the
    /// cap is the bitmask the firmware offers, the admin a one-hot choice
    /// (0 = auto, the firmware's own).
    pub struct Speed {
        pub name: &'static str,
        pub cap: (usize, u32, u32),
        pub admin: (usize, u32, u32),
        /// The standard's one-hot value and its name.
        pub want: u32,
        pub fec: &'static str,
        /// The cap field lists the standard when the firmware offers it. The
        /// adb gives the 50G-a-lane PAM4 caps only their non-standard
        /// low-latency FEC (bit 9), "all others are reserved": there the
        /// standard is what auto gives, and its absence says nothing.
        pub listed: bool,
    }

    const NO_FEC: u32 = 0x1;
    const RS: u32 = 0x4;
    /// RS(544,514) in the 16-bit PAM4 fields.
    const RS_544: u32 = 0x80;
    /// The interleaved RS(544,514) of 100G on one lane (802.3ck, clause 161).
    const RS_544_INT: u32 = 0x40;
    /// RS(544,514) on the quad FEC engine, the one the adb gives 200G lanes.
    const RS_544_QUAD: u32 = 0x10;

    const fn s(name: &'static str, cap: (usize, u32, u32), admin: (usize, u32, u32), want: u32, fec: &'static str) -> Speed {
        Speed { name, cap, admin, want, fec, listed: true }
    }

    const fn auto(name: &'static str, cap: (usize, u32, u32), admin: (usize, u32, u32)) -> Speed {
        Speed { name, cap, admin, want: RS_544, fec: "rs-544", listed: false }
    }

    /// Every speed whose standard FEC the driver sets: 10G/40G none,
    /// 25G/50G/100G (NRZ) RS(528), PAM4 lanes RS(544). The 25G and 50G
    /// admin fields must hold the same value (adb) - both RS here.
    pub const SPEEDS: &[Speed] = &[
        s("10g/40g", (0x10, 3, 0), (0x14, 3, 0), NO_FEC, "none"),
        s("25g", (0x10, 7, 4), (0x14, 7, 4), RS, "rs"),
        s("50g", (0x10, 11, 8), (0x14, 11, 8), RS, "rs"),
        s("100g", (0x10, 15, 12), (0x14, 15, 12), RS, "rs"),
        auto("50g-pam4", (0x1c, 15, 0), (0x24, 15, 0)),
        auto("100g-pam4x2", (0x1c, 31, 16), (0x24, 31, 16)),
        auto("200g-pam4x4", (0x18, 15, 0), (0x20, 15, 0)),
        auto("400g-pam4x8", (0x18, 31, 16), (0x20, 31, 16)),
        s("100g-pam4x1", (0x2c, 15, 0), (0x48, 15, 0), RS_544_INT, "rs-544"),
        s("200g-pam4x2", (0x2c, 31, 16), (0x48, 31, 16), RS_544, "rs-544"),
        s("400g-pam4x4", (0x28, 15, 0), (0x44, 15, 0), RS_544, "rs-544"),
        s("800g-pam4x8", (0x28, 31, 16), (0x44, 31, 16), RS_544, "rs-544"),
        s("200g-pam4x1", (0x5c, 15, 0), (0x64, 15, 0), RS_544_QUAD, "rs-544"),
        s("400g-pam4x2", (0x5c, 31, 16), (0x64, 31, 16), RS_544_QUAD, "rs-544"),
        s("800g-pam4x4", (0x58, 15, 0), (0x60, 15, 0), RS_544_QUAD, "rs-544"),
        s("1600g-pam4x8", (0x58, 31, 16), (0x60, 31, 16), RS_544_QUAD, "rs-544"),
    ];

    /// The 100G field when the medium is 100GBASE-LR4/ER4, whose standard is
    /// no FEC (802.3ba): it takes the place of `SPEEDS`' 100G row (#28).
    pub const LONG_REACH: Speed = s(super::LR4_FIELD, (0x10, 15, 12), (0x14, 15, 12), NO_FEC, "none");

    /// The speeds with the standard each has on this port.
    pub fn speeds(long_reach: bool) -> impl Iterator<Item = &'static Speed> {
        SPEEDS.iter().map(move |s| if long_reach && s.name == "100g" { &LONG_REACH } else { s })
    }

    /// The PPLM speed field for a protocol's `field` (`layout::PROTOS`).
    pub fn for_speed(speed: &str) -> Option<&'static Speed> {
        let name = match speed {
            "10g" | "40g" => "10g/40g",
            super::LR4_FIELD => return Some(&LONG_REACH),
            s => s,
        };
        SPEEDS.iter().find(|s| s.name == name)
    }

    fn field(b: &[u8], f: (usize, u32, u32)) -> u32 {
        get(b, f.0, f.1, f.2)
    }

    /// The speed whose admin must hold the same value as this one's: the
    /// adb's `pplm_reg_ext` says "25g_fec_override_admin and
    /// 50g_fec_override_admin must be set with the same value".
    pub fn partner(s: &Speed) -> Option<&'static Speed> {
        let name = match s.name {
            "25g" => "50g",
            "50g" => "25g",
            _ => return None,
        };
        SPEEDS.iter().find(|p| p.name == name)
    }

    /// Does this speed's own cap offer its standard?
    pub fn offered_alone(reg: &[u8], s: &Speed) -> bool {
        field(reg, s.cap) & s.want != 0
    }

    /// Can the standard be set for this speed: its cap offers it, and so
    /// does its partner's (25G and 50G are set together or not at all,
    /// finding 8a117b461612), since a write whose 25G and 50G admins differ
    /// breaks the register's contract and the firmware may refuse all of it.
    pub fn offered(reg: &[u8], s: &Speed) -> bool {
        offered_alone(reg, s)
            && match partner(s) {
                Some(p) => offered_alone(reg, p) && p.want == s.want,
                None => true,
            }
    }

    pub fn admin(reg: &[u8], s: &Speed) -> u32 {
        field(reg, s.admin)
    }

    /// Set every offered speed's admin to its standard in a PPLM read
    /// (the rest of it kept, a read-modify-write). The admin of a speed
    /// that does not offer its standard is left as it is; so are both of
    /// 25G and 50G when either does not offer RS (`offered`), so the two
    /// admins never differ because of this write. `long_reach`: the 100G
    /// medium's standard is no FEC. True if anything changed.
    pub fn apply(reg: &mut [u8], long_reach: bool) -> bool {
        let mut changed = false;
        for s in speeds(long_reach) {
            if offered(reg, s) && admin(reg, s) != s.want {
                put(reg, s.admin.0, s.admin.1, s.admin.2, s.want);
                changed = true;
            }
        }
        changed
    }

    /// `fec_mode_active` as the report names it. The adb's `pplm_reg_ext`
    /// says "Active FEC (bitmask)": bit n is its enum's mode n, the same bits
    /// as the cap/admin fields (bit 0 no FEC, bit 1 Firecode, bit 2 RS(528)).
    /// The first metal run (C2NR0Q2, ConnectX-4 Lx at 25G, #8) read a value
    /// the sequential enum has no 25G mode for, which only the bitmask
    /// explains (bit 2, RS). 0 (no bit) is taken as no FEC.
    pub fn active_name(v: u32) -> &'static str {
        if v == 0 {
            return "none";
        }
        if v.count_ones() != 1 {
            return "several";
        }
        match v.trailing_zeros() {
            0 => "none",
            1 => "fc",
            2 => "rs",
            3 => "rs-ll",
            4 => "rs-544-quad",
            6 => "rs-544-int",
            7 => "rs-544",
            9 => "rs-ll-50g",
            _ => "other",
        }
    }

    /// The `fec_mode_active` value that is a speed's standard. Interleaved
    /// RS(544,514) is RS(544,514).
    pub fn active_is(v: u32, fec: &str) -> bool {
        match active_name(v) {
            "rs-544-quad" | "rs-544-int" => fec == "rs-544",
            n => n == fec,
        }
    }
}

/// The port's and the vport's MTU (#7): PMTU, register 0x5003 (PRM 11.1.1,
/// Table 106), and `mtu` of the NIC vport context (PRM 7.3). Neither the PRM
/// nor the adb says whether they count the Ethernet header, a VLAN tag and
/// the FCS, so every sum here takes the reading that is safe for it
/// (docs/spec/cmd.md 6.21).
pub mod mtu {
    use super::get;

    pub const ID: u32 = 0x5003;
    pub const LEN: usize = 16;
    /// The SNP's `MaxPacketSize`: at most a jumbo packet, at least the
    /// ordinary one every port carries.
    pub const JUMBO: u32 = 9000;
    pub const ORDINARY: u32 = 1500;
    /// Header and VLAN tag: what a frame handed to or by the SNP adds.
    pub const HEADER: u32 = 14 + 4;
    /// Header, VLAN tag and FCS: what a frame on the wire adds.
    pub const WIRE: u32 = HEADER + 4;

    /// A PMTU read.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub struct Port {
        pub max: u32,
        pub admin: u32,
        pub oper: u32,
    }

    impl Port {
        pub fn read(r: &[u8]) -> Port {
            Port { max: get(r, 0x04, 31, 16), admin: get(r, 0x08, 31, 16), oper: get(r, 0x0c, 31, 16) }
        }

        /// What passes now. The operational MTU, or the configured one while
        /// there is none.
        fn passes(&self) -> u32 {
            if self.oper != 0 { self.oper } else { self.admin }
        }

        /// The admin MTU to write, if the one there does not do: too small
        /// for a jumbo packet by either reading, or large enough by either to
        /// let in a frame the `rx_buf`-byte receive buffers cannot hold,
        /// which would stop the RQ (PRM 7.12.7).
        pub fn wanted(&self, rx_buf: u32) -> Option<u32> {
            let want = (JUMBO + WIRE).min(self.max);
            let short = self.admin < want;
            let long = self.admin.max(self.oper) + WIRE > rx_buf;
            (want != 0 && want != self.admin && (short || long)).then_some(want)
        }

        /// Could a frame longer than the receive buffers still come in?
        pub fn overruns(&self, rx_buf: u32) -> bool {
            self.passes() > rx_buf
        }
    }

    /// The vport MTU to write for a port that passes `port`: none if it is
    /// 0 ("equal to the physical port MTU") or already as large.
    pub fn vport_wanted(vport: u32, port: &Port) -> Option<u32> {
        let want = (JUMBO + WIRE).min(if port.admin != 0 { port.admin } else { port.oper });
        (vport != 0 && vport < want).then_some(want)
    }

    /// The largest packet to offer (`MaxPacketSize`): what the port and the
    /// vport pass, if they count the whole frame on the wire. With no answer
    /// from PMTU, the ordinary one.
    pub fn packet(port: Option<&Port>, vport: u32) -> u32 {
        let Some(p) = port else { return ORDINARY };
        let limit = if vport != 0 { p.passes().min(vport) } else { p.passes() };
        limit.saturating_sub(WIRE).clamp(ORDINARY, JUMBO)
    }
}

/// PDDR, Port Diagnostics Database (register 0x5031), page 3 "Module Info":
/// what is plugged into the port. mstflint's adb, nodes `pddr_reg_ext`
/// (`page_select` 0x4.0, 8 bits; `page_data` from 0x8) and
/// `pddr_module_info_ext` (offsets below are within the page).
pub mod pddr {
    use super::{get, Fec};

    pub const ID: u32 = 0x5031;
    pub const LEN: usize = 0x100;
    pub const PAGE_SELECT: (usize, u32, u32) = (0x04, 7, 0);
    pub const MODULE_INFO_PAGE: u32 = 3;
    const PAGE: usize = 0x08;

    #[derive(Debug, PartialEq, Eq)]
    pub struct Module {
        /// `cable_identifier`, 0x4.8.
        pub identifier: u32,
        /// `ext_ethernet_compliance_code`, 0x0.8: SFF-8636 byte 192 of a
        /// QSFP28, SFF-8472 byte 36 of an SFP.
        pub compliance: u32,
        /// `cable_type`, 0x4.28.
        pub cable_type: u32,
        /// `cable_length`, 0x4.16, metres (non-CMIS).
        pub length: u32,
        /// `vendor_name` 0x14, `vendor_pn` 0x24: 16 ASCII bytes each.
        pub vendor: [u8; 16],
        pub pn: [u8; 16],
    }

    pub fn module(reg: &[u8]) -> Option<Module> {
        if reg.len() < PAGE + 0x34 {
            return None;
        }
        let p = &reg[PAGE..];
        let mut m = Module {
            identifier: get(p, 0x04, 15, 8),
            compliance: get(p, 0x00, 15, 8),
            cable_type: get(p, 0x04, 31, 28),
            length: get(p, 0x04, 23, 16),
            vendor: [0; 16],
            pn: [0; 16],
        };
        m.vendor.copy_from_slice(&p[0x14..0x24]);
        m.pn.copy_from_slice(&p[0x24..0x34]);
        Some(m)
    }

    impl Module {
        /// The single-mode 100G medium this module is and its FEC, if its
        /// compliance code names one (the adb lists the codes at
        /// `ext_ethernet_compliance_code`; #28, docs/spec/fec.md 5). QSFP28
        /// only: on an SFP28 the same codes are 25GBASE-LR/ER, whose
        /// standard is RS, and a CMIS module has another code table there.
        /// Any other code (SR4, CR4, unspecified) leaves it to PTYS.
        pub fn optic_100g(&self) -> Option<(&'static str, Fec)> {
            if self.identifier != 0 || self.cable_type == 4 {
                return None;
            }
            match self.compliance {
                3 => Some(("100GBASE-LR4", Fec::None)),
                4 => Some(("100GBASE-ER4", Fec::None)),
                6 => Some(("100G CWDM4", Fec::Rs)),
                7 => Some(("100G PSM4", Fec::Rs)),
                23 => Some(("100G CLR4", Fec::Rs)),
                _ => None,
            }
        }
    }

    fn identifier(v: u32) -> &'static str {
        match v {
            0 => "QSFP28",
            1 => "QSFP+",
            2 => "SFP28/SFP+",
            3 => "QSA",
            4 => "backplane",
            5 => "SFP-DD",
            6 => "QSFP-DD",
            7 => "QSFP-CMIS",
            8 => "OSFP",
            _ => "module",
        }
    }

    fn cable_type(v: u32) -> &'static str {
        match v {
            1 => "active cable",
            2 => "optical",
            3 => "passive copper",
            5 => "twisted pair",
            _ => "",
        }
    }

    fn ascii(b: &[u8]) -> &str {
        let n = b.iter().position(|&c| !(0x20..0x7f).contains(&c)).unwrap_or(b.len());
        core::str::from_utf8(&b[..n]).unwrap_or("").trim_end()
    }

    impl core::fmt::Display for Module {
        /// `SFP28/SFP+ optical FS SFP-25GSR-85`, `QSFP28 passive copper 3m …`
        /// or `no module`.
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            if self.cable_type == 4 {
                return f.write_str("no module");
            }
            f.write_str(identifier(self.identifier))?;
            let t = cable_type(self.cable_type);
            if !t.is_empty() {
                write!(f, " {t}")?;
            }
            if self.cable_type != 2 && self.length != 0 {
                write!(f, " {}m", self.length)?;
            }
            for s in [ascii(&self.vendor), ascii(&self.pn)] {
                if !s.is_empty() {
                    write!(f, " {s}")?;
                }
            }
            Ok(())
        }
    }
}

/// How setting the standard FEC went (#8), for the report line.
#[derive(Debug, PartialEq, Eq)]
pub enum FecResult<'a> {
    /// The standard is the port's admin (set now or already): the speed's
    /// `fec_override_cap` and `fec_override_admin` as read back, and the
    /// `fec_mode_active` read when the link is up.
    Standard { cap: u32, admin: u32, active: Option<u32> },
    /// The speed's cap field cannot list its standard (`pplm::Speed::listed`)
    /// and its admin is auto: the firmware picks, judged by what the link runs.
    Auto { field: &'static str, active: Option<u32> },
    /// No FEC field for the speed (1G, BASE-T): nothing to set, the standard is none.
    NoField,
    /// The firmware offers no override of the speed's standard (its cap).
    NotOffered { field: &'static str, fec: &'static str, cap: u32 },
    /// The speed's cap offers its standard but its partner's does not
    /// (25G/50G must hold the same admin), so neither was set.
    Unpaired { field: &'static str, fec: &'static str, cap: u32, partner: &'static str, partner_cap: u32 },
    /// The speed's admin holds another value than its standard.
    Admin { field: &'static str, admin: u32, want: u32 },
    Failed(&'a str),
}

impl FecResult<'_> {
    pub fn failed(&self) -> bool {
        matches!(
            self,
            FecResult::NotOffered { .. } | FecResult::Unpaired { .. } | FecResult::Admin { .. } | FecResult::Failed(_)
        )
    }
}

/// The FEC as the line reports it, from a PPLM read made after the link
/// wait (#22, finding b246593e3eb0): the field of the speed the port runs
/// when the link is up (`eth_proto_oper`), else of the fastest it can
/// (`eth_proto_capability`), checked against that speed's standard. A
/// 40G-capable port running 25G is judged on the 25G field, not 10G/40G.
pub fn fec_now(reg: Option<&[u8]>, modes: &Modes, up: bool, module: Option<&pddr::Module>) -> FecResult<'static> {
    let Some(s) = media(modes, up, module).and_then(|m| pplm::for_speed(m.field)) else {
        return FecResult::NoField;
    };
    let Some(r) = reg else {
        return FecResult::Failed("PPLM read refused");
    };
    let (o, hi, lo) = s.cap;
    let cap = get(r, o, hi, lo);
    let admin = pplm::admin(r, s);
    let active = up.then(|| {
        let (o, hi, lo) = pplm::ACTIVE;
        get(r, o, hi, lo)
    });
    if admin == s.want {
        FecResult::Standard { cap, admin, active }
    } else if admin == 0 && !s.listed && !pplm::offered_alone(r, s) {
        FecResult::Auto { field: s.name, active }
    } else if s.listed && !pplm::offered_alone(r, s) {
        FecResult::NotOffered { field: s.name, fec: s.fec, cap }
    } else if let Some(p) = pplm::partner(s).filter(|_| !pplm::offered(r, s)) {
        let (o, hi, lo) = p.cap;
        FecResult::Unpaired { field: s.name, fec: s.fec, cap, partner: p.name, partner_cap: get(r, o, hi, lo) }
    } else {
        FecResult::Admin { field: s.name, admin, want: s.want }
    }
}

/// What a bound port reports: the one line per port (#8).
pub struct Report<'a> {
    pub version: &'a str,
    /// The PCI location, ID and name, e.g. `0000:84:00.0 15b3:1015 ConnectX-4 Lx`.
    pub nic: &'a str,
    pub port: u32,
    pub mac: [u8; 6],
    pub modes: Modes,
    pub up: bool,
    /// What PDDR says is plugged in, if it answered.
    pub module: Option<&'a pddr::Module>,
    pub fec: FecResult<'a>,
}

impl core::fmt::Display for Report<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let m = self.mac;
        write!(
            f,
            "stormnic-mlx5 {}: {} port {}: MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, ",
            self.version, self.nic, self.port, m[0], m[1], m[2], m[3], m[4], m[5]
        )?;
        match media(&self.modes, self.up, self.module) {
            Some(md) => {
                write!(f, "{} {}{}, ", md, md.speed, if md.running { "" } else { " capable" })?;
                if let Some(m) = self.module {
                    write!(f, "{m}, ")?;
                }
                let std = md.fec.name();
                match self.fec {
                    FecResult::Standard { cap, admin, active: Some(a) } if !pplm::active_is(a, std) => write!(
                        f,
                        "FEC FAILED: standard {std} for {md} set (PPLM {} cap {cap:#x} admin {admin:#x}), \
                         but the link runs {} (fec_mode_active {a:#x}), ",
                        md.field,
                        pplm::active_name(a)
                    )?,
                    FecResult::Auto { field, active: Some(a) } if !pplm::active_is(a, std) => write!(
                        f,
                        "FEC FAILED: standard {std} for {md} is the firmware's to pick ({field} admin auto), \
                         but the link runs {} (fec_mode_active {a:#x}), ",
                        pplm::active_name(a)
                    )?,
                    FecResult::Standard { active, .. } | FecResult::Auto { active, .. } => {
                        write!(f, "fec {std} (standard for {md}")?;
                        if active.is_some() {
                            write!(f, ", running {std}")?;
                        }
                        f.write_str("), ")?
                    }
                    FecResult::NoField => write!(f, "fec {std} (standard for {md}), ")?,
                    FecResult::NotOffered { field, fec, cap } => write!(
                        f,
                        "FEC FAILED: standard {std} for {md} not set: the firmware offers no {fec} override for {field} (cap {cap:#x}), "
                    )?,
                    FecResult::Unpaired { field, fec, cap, partner, partner_cap } => write!(
                        f,
                        "FEC FAILED: standard {std} for {md} not set: {field} and {partner} admin must match, \
                         and the firmware offers no {fec} override for {partner} (cap {partner_cap:#x}; {field} cap {cap:#x}), "
                    )?,
                    FecResult::Admin { field, admin, want } => write!(
                        f,
                        "FEC FAILED: standard {std} for {md} not set: {field} admin reads back {admin:#x}, not {want:#x}, "
                    )?,
                    FecResult::Failed(why) => write!(f, "FEC FAILED: standard {std} for {md} not set: {why}, ")?,
                }
            }
            None => write!(f, "media unknown (PTYS names no protocol), FEC FAILED: no media, so no standard, ")?,
        }
        f.write_str(if self.up { "link up" } else { "no link" })
    }
}

/// The card's own account of a port with no link (#13): PDDR's
/// troubleshooting, operation, link-down, module and latched-flag pages,
/// PTYS, PAOS, PPLM and PMLP, decoded for one console line each. Layouts from
/// mstflint's adb, nodes `pddr_troubleshooting_page_ext`,
/// `pddr_monitor_opcode_ext`, `pddr_operation_info_page_ext`,
/// `pddr_link_down_info_page_ext`, `pddr_module_info_ext`,
/// `module_latched_flag_info_ext`, `ptys_reg_ext`, `paos_reg_ext`,
/// `pplm_reg_ext`, `pmlp_reg_ext` (docs/spec/linkdiag.md). Each type takes a
/// whole register read (offsets as in the adb, PDDR pages from 08h).
pub mod diag {
    use super::{get, Proto, EXT_PROTOS, PROTOS};
    use core::fmt::{self, Display, Formatter};

    pub const PAGE_OPERATION: u32 = 0;
    pub const PAGE_TROUBLESHOOTING: u32 = 1;
    pub const PAGE_LINK_DOWN: u32 = 6;
    pub const PAGE_MODULE_FLAGS: u32 = 9;
    /// PDDR `module_info_ext` (04h 30:29): the unit of the module page's
    /// power fields, 0 dBm, 1 uW.
    pub const MODULE_INFO_EXT: (usize, u32, u32) = (0x04, 30, 29);
    pub const PMLP_ID: u32 = 0x5002;
    pub const PMLP_LEN: usize = 0x40;
    const PAGE: usize = 0x08;

    fn pg(r: &[u8], off: usize, hi: u32, lo: u32) -> u32 {
        get(r, PAGE + off, hi, lo)
    }

    /// A read too short for its layout says so (a Display never fails).
    fn short(f: &mut Formatter<'_>, what: &str, r: &[u8], need: usize) -> Result<bool, fmt::Error> {
        if r.len() < need {
            write!(f, "{what}: short read ({} bytes)", r.len())?;
            return Ok(true);
        }
        Ok(false)
    }

    /// What the adb's `pddr_monitor_opcode_ext` says a status opcode means.
    pub fn monitor_opcode(v: u32) -> &'static str {
        match v {
            0 => "no issue observed",
            1 => "port closed by command (PAOS)",
            60 => "no partner detected for a long time",
            2..=4 | 38 | 39 | 69 => "auto-negotiation failure",
            5..=8 | 62..=66 => "link training failure",
            9..=13 => "logical mismatch between link partners",
            14 => "remote fault received",
            15 | 17 | 42 | 48 | 49 | 52 => "bad signal integrity",
            16 | 24..=32 => "cable compliance code mismatch (protocol mismatch between cable and port)",
            18 | 19 | 22 | 23 | 50 | 55 => "internal error",
            34 | 35 => "speed degradation",
            56 => "module lanes frequency not synced",
            57 => "signal not detected",
            70 => "link not healthy, BER does not meet criteria",
            71 => "serdes uphy fatal indication / invalid port speed configuration",
            72 => "serdes ophy fatal indication",
            91 => "link-up failed, local device BER passes criteria",
            128 => "troubleshooting in process",
            1023 => "info not available",
            1024 => "cable is unplugged",
            1025 => "long range for non-Mellanox cable/module",
            1026 => "bus stuck (I2C data or clock shorted)",
            1027 => "bad/unsupported EEPROM",
            1028 => "part number list",
            1029 => "unsupported cable",
            1030 => "module temperature shutdown",
            1031 => "shorted cable",
            1032 => "power budget exceeded",
            1033 => "management forced down the port",
            1034 => "module is disabled by command",
            1035 => "system power exceeded, module powered off",
            1036 => "module's PMD type is not enabled (PMTPS)",
            1040 => "PCIe slot power exceeded",
            1042 => "module state machine fault",
            1043..=1046 => "module's stamping speed degeneration",
            1047 | 1048 => "module DataPath FSM fault",
            1050..=1053 => "module boot error",
            1054 => "module forced to low power by command",
            _ => "opcode not in the adb",
        }
    }

    fn ascii(b: &[u8]) -> &str {
        let n = b.iter().position(|&c| !(0x20..0x7f).contains(&c)).unwrap_or(b.len());
        core::str::from_utf8(&b[..n]).unwrap_or("").trim_end()
    }

    /// PDDR page 1: `monitor_opcode` (page 04h 15:0) and the firmware's own
    /// `status_message` (page 0Ch, NUL-terminated ASCII).
    pub struct Troubleshooting<'a>(pub &'a [u8]);

    impl Troubleshooting<'_> {
        pub fn opcode(&self) -> Option<u32> {
            (self.0.len() >= PAGE + 0x08).then(|| pg(self.0, 0x04, 15, 0))
        }
    }

    impl Display for Troubleshooting<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            if short(f, "PDDR troubleshooting", self.0, PAGE + 0x0c)? {
                return Ok(());
            }
            let op = self.opcode().unwrap_or(0);
            write!(f, "PDDR troubleshooting: monitor_opcode {op} ({})", monitor_opcode(op))?;
            let msg = ascii(&self.0[PAGE + 0x0c..]);
            if !msg.is_empty() {
                write!(f, ", firmware says \"{msg}\"")?;
            }
            Ok(())
        }
    }

    fn phy_mngr(v: u32) -> &'static str {
        const N: [&str; 18] = [
            "Disabled", "Open_port", "Polling", "Active", "Close_port", "Phy_up", "Sleep", "Rx_disable",
            "Signal_detect", "Receiver_detect", "Sync_peer", "Negotiation", "Training", "SubFSM_active",
            "Protocol_Detect", "Unknown", "Reserved", "Waiting_state",
        ];
        N.get(v as usize).copied().unwrap_or("?")
    }

    fn eth_an(v: u32) -> &'static str {
        const N: [&str; 8] =
            ["ENABLE", "XMIT_DISABLE", "ABILITY_DETECT", "ACK_DETECT", "COMPLETE_ACK", "AN_GOOD_CHECK", "AN_GOOD", "NEXT_PAGE_WAIT"];
        N.get(v as usize).copied().unwrap_or("?")
    }

    fn neg_mode(v: u32) -> &'static str {
        match v {
            0 => "not negotiated (force mode)",
            1 => "MLPN rev0",
            2 => "CL73",
            3 => "parallel detect (partner in force mode)",
            4 => "IB",
            _ => "?",
        }
    }

    fn loopback(v: u32) -> &'static str {
        match v {
            0 => "none",
            1 => "phy remote",
            2 => "phy local",
            4 => "external local",
            _ => "?",
        }
    }

    /// PDDR page 0, `pddr_operation_info_page_ext`.
    pub struct Operation<'a>(pub &'a [u8]);

    impl Display for Operation<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let r = self.0;
            if short(f, "PDDR operation", r, PAGE + 0x20)? {
                return Ok(());
            }
            let (pm, an, nm, lb) = (pg(r, 4, 31, 24), pg(r, 4, 23, 16), pg(r, 0, 19, 16), pg(r, 0x18, 11, 0));
            write!(
                f,
                "PDDR operation: phy_mngr_fsm_state {pm} ({}), eth_an_fsm_state {an} ({}), neg_mode_active {nm} ({}), \
                 proto_active {:#x}, phy_manager_link_enabled {:#x}, core_to_phy_link_enabled {:#x}, \
                 cable_proto_cap {:#x}, link_active {:#x}, loopback_mode {lb} ({}), fec_mode_request {:#x}, \
                 fec_mode_active {:#x}",
                phy_mngr(pm),
                eth_an(an),
                neg_mode(nm),
                pg(r, 0, 23, 20),
                pg(r, 0x08, 31, 0),
                pg(r, 0x0c, 31, 0),
                pg(r, 0x10, 31, 0),
                pg(r, 0x14, 31, 0),
                loopback(lb),
                pg(r, 0x1c, 15, 0),
                pg(r, 0x1c, 31, 16),
            )
        }
    }

    /// PDDR page 6, `pddr_link_down_info_page_ext`: the last link drop.
    pub struct LinkDown<'a>(pub &'a [u8]);

    impl Display for LinkDown<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let r = self.0;
            if short(f, "PDDR last link down", r, PAGE + 0x38)? {
                return Ok(());
            }
            let blame = ["unknown", "local phy", "remote phy"];
            let intent = ["unknown", "intentional", "unintentional"];
            let (b, i) = (pg(r, 0, 3, 0), pg(r, 0, 7, 4));
            write!(
                f,
                "PDDR last link down: down_blame {b} ({}), down_intent {i} ({}), local_reason_opcode {}, \
                 remote_reason_opcode {}, e2e_reason_opcode {}, recovery_entry_reason {}, pcs_phy_state_latched {:#x}",
                blame.get(b as usize).copied().unwrap_or("?"),
                intent.get(i as usize).copied().unwrap_or("?"),
                pg(r, 0x04, 7, 0),
                pg(r, 0x08, 7, 0),
                pg(r, 0x0c, 7, 0),
                pg(r, 0x04, 23, 16),
                pg(r, 0x34, 31, 0),
            )
        }
    }

    /// The lanes a port uses: PMLP `width`, at least 1, at most 8.
    pub fn lanes(pmlp: Option<&[u8]>) -> usize {
        pmlp.filter(|r| r.len() >= 4).map_or(1, |r| (get(r, 0, 7, 0) as usize).clamp(1, 8))
    }

    /// One lane's 16-bit field of the module page: lane 2k at 31:16 and
    /// lane 2k+1 at 15:0 of dword `base + 4k`.
    fn lane16(r: &[u8], base: usize, lane: usize) -> u32 {
        let off = base + 4 * (lane / 2);
        if lane.is_multiple_of(2) {
            pg(r, off, 31, 16)
        } else {
            pg(r, off, 15, 0)
        }
    }

    fn list(f: &mut Formatter<'_>, name: &str, n: usize, v: impl Fn(usize) -> i64) -> fmt::Result {
        write!(f, ", {name} [")?;
        for l in 0..n {
            write!(f, "{}{}", if l == 0 { "" } else { " " }, v(l))?;
        }
        f.write_str("]")
    }

    /// PDDR page 3 monitors, `pddr_module_info_ext`: the module page read
    /// in dBm (`dbm`) and, if it answered, again in uW (`uw`), so the power
    /// fields' resolution can be told from the pair (HW-CHECK 1, linkdiag.md).
    pub struct Monitors<'a> {
        pub dbm: &'a [u8],
        pub uw: Option<&'a [u8]>,
        pub lanes: usize,
    }

    fn module_st(v: u32) -> &'static str {
        ["reserved", "LowPwr", "PwrUp", "Ready", "PwrDn", "Fault"].get(v as usize).copied().unwrap_or("?")
    }

    impl Display for Monitors<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let r = self.dbm;
            if short(f, "PDDR module", r, PAGE + 0x9c)? {
                return Ok(());
            }
            let v = pg(r, 0x4c, 15, 0);
            let t = pg(r, 0x4c, 31, 16) as u16 as i16 as i32;
            let tenths = t * 10 / 256;
            write!(
                f,
                "PDDR module: {}.{:04} V, {}{}.{} C, monitor_cap_mask {:#x}",
                v / 10000,
                v % 10000,
                if tenths < 0 { "-" } else { "" },
                tenths.abs() / 10,
                tenths.abs() % 10,
                pg(r, 0x9c, 15, 8)
            )?;
            let n = self.lanes;
            let signed = |r: &[u8], base: usize, l: usize| i64::from(lane16(r, base, l) as u16 as i16);
            list(f, "rx_power dBm-field", n, |l| signed(r, 0x50, l))?;
            list(f, "tx_power dBm-field", n, |l| signed(r, 0x60, l))?;
            if let Some(u) = self.uw.filter(|u| u.len() >= PAGE + 0x70) {
                list(f, "rx_power uW-field", n, |l| i64::from(lane16(u, 0x50, l)))?;
                list(f, "tx_power uW-field", n, |l| i64::from(lane16(u, 0x60, l)))?;
            }
            list(f, "tx_bias uA", n, |l| i64::from(lane16(r, 0x70, l)) * 2)?;
            let st = pg(r, 0x94, 31, 29);
            write!(f, ", module_st {st} ({}, CMIS only)", module_st(st))
        }
    }

    /// PDDR page 9, `module_latched_flag_info_ext`: per-lane bitmasks.
    pub struct Flags<'a>(pub &'a [u8]);

    impl Display for Flags<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let r = self.0;
            if short(f, "PDDR module flags", r, PAGE + 0x18)? {
                return Ok(());
            }
            write!(
                f,
                "PDDR module flags (latched, bit per lane): rx_los {:#x} (rx_los_cap {}), tx_fault {:#x}, tx_los {:#x}, \
                 rx_cdr_lol {:#x}, tx_cdr_lol {:#x}, rx_power_lo_al {:#x}, rx_power_hi_al {:#x}, tx_power_lo_al {:#x}, \
                 tx_bias_lo_al {:#x}, temp_flags {:#x}, vcc_flags {:#x}",
                pg(r, 0x10, 31, 24),
                pg(r, 0, 0, 0),
                pg(r, 0x04, 31, 24),
                pg(r, 0x04, 23, 16),
                pg(r, 0x10, 23, 16),
                pg(r, 0x04, 15, 8),
                pg(r, 0x14, 23, 16),
                pg(r, 0x14, 31, 24),
                pg(r, 0x08, 23, 16),
                pg(r, 0x0c, 23, 16),
                pg(r, 0, 31, 28),
                pg(r, 0, 27, 24),
            )
        }
    }

    /// The PRM Table 108 names of a PTYS mask, e.g. `25GBASE-SR,25GBASE-KR`.
    pub struct Protos(pub u32);

    impl Display for Protos {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            Named(PROTOS, self.0).fmt(f)
        }
    }

    /// A mask's names in one of the two protocol tables.
    struct Named(&'static [Proto], u32);

    impl Display for Named {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let mut first = true;
            for p in self.0.iter().filter(|p| self.1 & (1 << p.bit) != 0) {
                write!(f, "{}{}", if first { "" } else { "," }, p.media)?;
                first = false;
            }
            if first {
                f.write_str("none")?;
            }
            Ok(())
        }
    }

    fn an_status(v: u32) -> &'static str {
        match v {
            0 => "unavailable",
            1 => "AN completed",
            2 => "AN performed but failed",
            3 => "AN not performed, link up",
            4 => "AN not performed, link down",
            _ => "?",
        }
    }

    /// PTYS, `ptys_reg_ext`: what the port may and does run, and its AN.
    pub struct Ptys<'a>(pub &'a [u8]);

    impl Display for Ptys<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let r = self.0;
            if short(f, "PTYS", r, 0x30)? {
                return Ok(());
            }
            let (cap, admin, oper) = (get(r, 0x0c, 31, 0), get(r, 0x18, 31, 0), get(r, 0x24, 31, 0));
            let an = get(r, 0x04, 31, 28);
            write!(
                f,
                "PTYS: eth_proto_capability {cap:#010x} ({}), eth_proto_admin {admin:#010x} ({}), \
                 eth_proto_oper {oper:#010x} ({}), ext cap/admin/oper {:#x}/{:#x}/{:#x}, an_disable_cap {}, \
                 an_disable_admin {}, an_status {an} ({}), connector_type {}",
                Protos(cap),
                Protos(admin),
                Protos(oper),
                get(r, 0x08, 31, 0),
                get(r, 0x14, 31, 0),
                get(r, 0x20, 31, 0),
                get(r, 0, 29, 29),
                get(r, 0, 30, 30),
                an_status(an),
                get(r, 0x2c, 3, 0),
            )?;
            let (cap, oper) = (get(r, 0x08, 31, 0), get(r, 0x20, 31, 0));
            if cap != 0 {
                write!(f, ", ext cap {}, ext oper {}", Named(EXT_PROTOS, cap), Named(EXT_PROTOS, oper))?;
            }
            Ok(())
        }
    }

    fn paos_admin(v: u32) -> &'static str {
        match v {
            1 => "up",
            2 => "down by configuration",
            3 => "up once",
            4 => "disabled by system",
            6 => "sleep",
            _ => "?",
        }
    }

    fn paos_oper(v: u32) -> &'static str {
        match v {
            1 => "up",
            2 => "down",
            4 => "down by port failure",
            _ => "?",
        }
    }

    /// PAOS admin/oper and PPLM's FEC dwords raw (0Ch active, 10h caps,
    /// 14h admins), on one line; either may be missing.
    pub struct PaosPplm<'a> {
        pub paos: Option<&'a [u8]>,
        pub pplm: Option<&'a [u8]>,
    }

    impl Display for PaosPplm<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            match self.paos.filter(|r| r.len() >= 4) {
                Some(r) => {
                    let (a, o) = (get(r, 0, 11, 8), get(r, 0, 3, 0));
                    write!(f, "PAOS: admin_status {a} ({}), oper_status {o} ({})", paos_admin(a), paos_oper(o))?
                }
                None => f.write_str("PAOS: not answered")?,
            }
            match self.pplm.filter(|r| r.len() >= 0x18) {
                Some(r) => write!(
                    f,
                    "; PPLM raw: 0Ch {:#010x} (fec_mode_active), 10h {:#010x} (caps), 14h {:#010x} (admins)",
                    get(r, 0x0c, 31, 0),
                    get(r, 0x10, 31, 0),
                    get(r, 0x14, 31, 0)
                ),
                None => f.write_str("; PPLM: not answered"),
            }
        }
    }

    /// PMLP, `pmlp_reg_ext`: the port's width and each lane's module and
    /// module lanes. Width 0 is an unmapped port, which never links.
    pub struct Pmlp<'a>(pub &'a [u8]);

    impl Display for Pmlp<'_> {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            let r = self.0;
            if short(f, "PMLP", r, 0x24)? {
                return Ok(());
            }
            let w = get(r, 0, 7, 0);
            write!(f, "PMLP: width {w}")?;
            if w == 0 {
                return f.write_str(" (unmapped: the port maps to no lane)");
            }
            for l in 0..(w as usize).min(8) {
                let off = 4 + 4 * l;
                write!(
                    f,
                    ", lane {l}: module {} tx_lane {} rx_lane {}",
                    get(r, off, 7, 0),
                    get(r, off, 19, 16),
                    get(r, off, 27, 24)
                )?;
            }
            Ok(())
        }
    }
}
