//! `src/layout.rs`: bit fields, command headers and signatures (PRM 7.14).
//! Run by `scripts/test-host.sh`.
#[allow(dead_code)]
#[path = "../src/layout.rs"]
mod layout;
use layout::*;

fn xor(b: &[u8]) -> u8 {
    b.iter().fold(0, |a, &x| a ^ x)
}

#[test]
fn fields_are_big_endian_dword_bits() {
    let mut b = [0u8; 8];
    put(&mut b, 0, 31, 16, 0x0102);
    put(&mut b, 4, 15, 0, 0xabcd);
    assert_eq!(b, [0x01, 0x02, 0, 0, 0, 0, 0xab, 0xcd]);
    assert_eq!(get(&b, 0, 31, 16), 0x0102);
    assert_eq!(get(&b, 4, 7, 0), 0xcd);
    // A field leaves its neighbours alone and is truncated to its width.
    put(&mut b, 0, 3, 0, 0xff);
    assert_eq!(b[3], 0x0f);
    assert_eq!(get(&b, 0, 31, 16), 0x0102);
    put(&mut b, 0, 31, 0, 0xdead_beef);
    assert_eq!(get(&b, 0, 31, 0), 0xdead_beef);
}

#[test]
fn sixty_four_bit_values_are_high_dword_first() {
    let mut b = [0u8; 8];
    put64(&mut b, 0, 0x1122_3344_5566_7788);
    assert_eq!(b, [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
}

#[test]
fn command_header() {
    let mut b = [0u8; 16];
    header(&mut b, op::QUERY_HCA_CAP, 1);
    assert_eq!(&b[..8], &[0x01, 0x00, 0, 0, 0, 0, 0, 1]);
}

#[test]
fn entry_signature_makes_the_xor_ff() {
    let mut e = [0u8; entry::SIZE];
    e[entry::TYPE] = entry::TYPE_PCIE;
    e[entry::IN_LEN + 3] = 0x10;
    e[entry::IN_INLINE] = 0x01;
    e[entry::TOKEN] = 0x5a;
    e[entry::SIG] = sig::entry(&e);
    assert_eq!(xor(&e), 0xff);
}

#[test]
fn mailbox_signatures_make_both_xors_ff() {
    let mut m = [0u8; mbox::SIZE];
    for (i, b) in m[..mbox::DATA].iter_mut().enumerate() {
        *b = i as u8;
    }
    m[mbox::NEXT + 6] = 0x04;
    m[mbox::BLOCK_NUM + 3] = 2;
    m[mbox::TOKEN] = 0x33;
    let (ctrl, all) = sig::mailbox(&m);
    m[mbox::CTRL_SIG] = ctrl;
    m[mbox::SIG] = all;
    // The control part with the signature byte taken as 0, and the block.
    let mut c = m[mbox::DATA..].to_vec();
    *c.last_mut().unwrap() = 0;
    assert_eq!(xor(&c), 0xff);
    assert_eq!(xor(&m), 0xff);
}

#[test]
fn names() {
    assert_eq!(op_name(op::INIT_HCA), "INIT_HCA");
    assert_eq!(status_name(0x03), "BAD_PARAM");
    assert_eq!(delivery_name(0x1), "signature error");
    assert_eq!(health_name(0x7), "DEAD_IRISC");
}

#[test]
fn minimum_frame_is_all_inline_in_two_wqebbs() {
    let frame: Vec<u8> = (0..60u8).collect();
    let mut w = [0u8; wqe::MAX];
    let bbs = wqe::send(&mut w, 0x1234, 0x56, &frame, 0x100, 0x1000);
    // ctrl + eth (1 + ceil(58/16) = 5) = 6 octowords → 2 WQEBBs.
    assert_eq!(get(&w, 0x04, 5, 0), 6);
    assert_eq!(bbs, 2);
    assert_eq!(get(&w, 0x00, 23, 8), 0x1234);
    assert_eq!(get(&w, 0x00, 7, 0), 0x0a);
    assert_eq!(get(&w, 0x04, 31, 8), 0x56);
    assert_eq!(w[0x0b], 0x08);
    assert_eq!(get(&w, 0x1c, 25, 16), 60);
    assert_eq!(&w[0x1e..0x1e + 60], &frame[..]);
}

#[test]
fn small_frame_fits_one_wqebb() {
    let frame = [0xaau8; 18];
    let mut w = [0u8; wqe::MAX];
    // ctrl + eth (1 + 1) = 3 octowords.
    assert_eq!(wqe::send(&mut w, 0, 1, &frame, 0, 0), 1);
    assert_eq!(get(&w, 0x04, 5, 0), 3);
}

#[test]
fn long_frame_inlines_the_headers_and_points_at_the_rest() {
    let frame = vec![0x55u8; 1514];
    let mut w = [0u8; wqe::MAX];
    let bbs = wqe::send(&mut w, 7, 9, &frame, 0xabcd, 0x2000);
    assert_eq!(bbs, 2);
    assert_eq!(get(&w, 0x04, 5, 0), 8);
    assert_eq!(get(&w, 0x1c, 25, 16), wqe::INLINE_MAX as u32);
    // The pointer segment is the eighth octoword.
    assert_eq!(get(&w, 0x70, 31, 31), 0);
    assert_eq!(get(&w, 0x70, 30, 0), (1514 - wqe::INLINE_MAX) as u32);
    assert_eq!(get(&w, 0x74, 31, 0), 0xabcd);
    assert_eq!(u64::from_be_bytes(w[0x78..0x80].try_into().unwrap()), 0x2000 + wqe::INLINE_MAX as u64);
}

#[test]
fn cqe_ownership_follows_the_wrap_bit() {
    // Before the device writes anything, nothing is ready.
    assert!(!cqe::ready(cqe::INIT, 0, 4));
    // First pass: owner 0 is software's.
    assert!(cqe::ready(0x20, 3, 4));
    assert!(!cqe::ready(0x21, 3, 4));
    // Second pass (counter 16..31 with 16 entries): owner 1.
    assert!(cqe::ready(0x21, 16, 4));
    assert!(!cqe::ready(0x20, 16, 4));
    // An invalid opcode never is.
    assert!(!cqe::ready(0xf0, 0, 4));
    assert!(!cqe::eqe_ready(1, 0, 6));
    assert!(cqe::eqe_ready(0, 0, 6));
    assert!(cqe::eqe_ready(1, 64, 6));
}

/// The Table 108 masks alone, as a ConnectX-4 Lx reads.
fn modes(cap: u32, oper: u32) -> Modes {
    Modes { cap, oper, ..Modes::default() }
}

fn speed_of(oper: u32) -> &'static str {
    media(&modes(0, oper), true, None).filter(|m| m.running).map_or("", |m| m.speed)
}

#[test]
fn speeds() {
    assert_eq!(speed_of(1 << 13), "10g");
    assert_eq!(speed_of(1 << 27), "25g");
    assert_eq!(speed_of(1 << 1), "1g");
    assert_eq!(speed_of(0), "");
    // The highest speed in the mask wins, whatever its bit number.
    assert_eq!(speed_of(1 << 29 | 1 << 20), "100g");
    assert_eq!(speed_of(1 << 31 | 1 << 16), "50g");
}

#[test]
fn every_prm_table_108_bit_is_named_once() {
    // 9, 10 and 23 to 26 are the adb's (#28).
    let bits = [0, 1, 2, 3, 4, 6, 7, 9, 10, 12, 13, 14, 15, 16, 18, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31];
    for b in bits {
        assert_eq!(PROTOS.iter().filter(|p| p.bit == b).count(), 1, "bit {b}");
    }
    assert_eq!(PROTOS.len(), bits.len());
    // Highest speed first, so `fastest` finds the top speed first.
    assert!(PROTOS.windows(2).all(|w| w[0].mbps >= w[1].mbps));
}

#[test]
fn standard_fec_per_media_and_speed() {
    // Owner, 2026-11-14: 25G RS; 10G/40G none; 50G/100G (NRZ) RS, but
    // 100GBASE-LR4/ER4 none (802.3ba, #28).
    for p in PROTOS {
        let want = match p.mbps {
            _ if p.bit == 23 => Fec::None,
            25_000 | 50_000 | 100_000 => Fec::Rs,
            _ => Fec::None,
        };
        assert_eq!(p.fec, want, "{}", p.media);
        assert!(p.media.starts_with(&p.speed[..p.speed.len() - 1]) || p.mbps == 1_000 || p.media == "SGMII-100M", "{}", p.media);
    }
    assert_eq!(Fec::Rs.name(), "rs");
    assert_eq!(Fec::None.name(), "none");
}

#[test]
fn media_from_oper_when_up_else_capability() {
    // ConnectX-4 Lx: capability 1G..25G; running 25GBASE-SR.
    let cap = 1 << 29 | 1 << 28 | 1 << 27 | 1 << 13 | 1 << 12 | 1 << 4 | 1 << 1;
    let m = media(&modes(cap, 1 << 29), true, None).unwrap();
    assert!(m.running);
    assert_eq!((m.to_string().as_str(), m.speed, m.fec), ("25GBASE-SR", "25g", Fec::Rs));
    let m = media(&modes(cap, 0), false, None).unwrap();
    assert!(!m.running);
    assert_eq!(m.to_string(), "25GBASE-SR/KR/CR");
    // Up at 10G: the link's media and none.
    let m = media(&modes(cap, 1 << 12), true, None).unwrap();
    assert_eq!((m.to_string().as_str(), m.fec), ("10GBASE-CR", Fec::None));
    // Up but PTYS oper empty: fall back to the capability.
    assert!(!media(&modes(cap, 0), true, None).unwrap().running);
    assert!(media(&modes(0, 0), false, None).is_none());
}

fn module() -> pddr::Module {
    let mut r = vec![0u8; pddr::LEN];
    // page data from 0x8: identifier 2 (SFP28/SFP+), type 2 (optical).
    put(&mut r, 0x8 + 0x4, 15, 8, 2);
    put(&mut r, 0x8 + 0x4, 31, 28, 2);
    r[0x8 + 0x14..0x8 + 0x14 + 16].copy_from_slice(b"FS              ");
    r[0x8 + 0x24..0x8 + 0x24 + 16].copy_from_slice(b"SFP-25GSR-85    ");
    pddr::module(&r).unwrap()
}

#[test]
fn pddr_module_info() {
    assert_eq!(module().to_string(), "SFP28/SFP+ optical FS SFP-25GSR-85");
    let mut r = vec![0u8; pddr::LEN];
    put(&mut r, 0x8 + 0x4, 31, 28, 3);
    put(&mut r, 0x8 + 0x4, 23, 16, 3);
    r[0x8 + 0x14..0x8 + 0x18].copy_from_slice(b"Mlnx");
    assert_eq!(pddr::module(&r).unwrap().to_string(), "QSFP28 passive copper 3m Mlnx");
    put(&mut r, 0x8 + 0x4, 31, 28, 4);
    assert_eq!(pddr::module(&r).unwrap().to_string(), "no module");
    assert!(pddr::module(&r[..0x20]).is_none());
    assert_eq!(pddr::PAGE_SELECT, (0x04, 7, 0));
}

/// A PPLM read as a ConnectX-4 Lx might give it: 10/40G offers none and FC,
/// 25G and 50G none, FC and RS; admins auto (0); 100G offers nothing.
fn pplm_read() -> Vec<u8> {
    let mut r = vec![0u8; pplm::LEN];
    put(&mut r, 0x10, 3, 0, 0x3);
    put(&mut r, 0x10, 7, 4, 0x7);
    put(&mut r, 0x10, 11, 8, 0x7);
    // Bits the RMW must keep (plr_* admin at 0xC 31:24, 56G admin).
    put(&mut r, 0x0c, 31, 24, 0xa5);
    put(&mut r, 0x14, 19, 16, 0x2);
    r
}

#[test]
fn pplm_sets_each_offered_speed_to_its_standard() {
    let mut r = pplm_read();
    assert!(pplm::apply(&mut r, false));
    assert_eq!(get(&r, 0x14, 3, 0), 0x1, "10G/40G: no FEC");
    assert_eq!(get(&r, 0x14, 7, 4), 0x4, "25G: RS");
    assert_eq!(get(&r, 0x14, 11, 8), 0x4, "50G: RS, as 25G must be");
    assert_eq!(get(&r, 0x14, 15, 12), 0, "100G: not offered, left auto");
    assert_eq!(get(&r, 0x0c, 31, 24), 0xa5);
    assert_eq!(get(&r, 0x14, 19, 16), 0x2, "56G left as it was");
    assert_eq!(get(&r, 0x24, 15, 0), 0, "PAM4: not offered, left auto");
    // A second pass changes nothing.
    assert!(!pplm::apply(&mut r, false));
    let s25 = pplm::for_speed("25g").unwrap();
    assert!(pplm::offered(&r, s25));
    assert_eq!(pplm::admin(&r, s25), s25.want);
    let s100 = pplm::for_speed("100g").unwrap();
    assert!(!pplm::offered(&r, s100));
}

#[test]
fn pplm_sets_25g_and_50g_together_or_not_at_all() {
    // Finding 8a117b461612: the adb says the 25G and 50G admins must hold
    // the same value. A cap skew (one offers RS, the other not) must not
    // give a write with 25G RS and 50G auto: both are left as they were.
    let (s25, s50) = (pplm::for_speed("25g").unwrap(), pplm::for_speed("50g").unwrap());
    assert_eq!(pplm::partner(s25).unwrap().name, "50g");
    assert_eq!(pplm::partner(s50).unwrap().name, "25g");
    assert!(pplm::partner(pplm::for_speed("100g").unwrap()).is_none());
    for (cap25, cap50) in [(0x7, 0x3), (0x3, 0x7), (0x7, 0x0), (0x0, 0x7)] {
        let mut r = pplm_read();
        put(&mut r, 0x10, 7, 4, cap25);
        put(&mut r, 0x10, 11, 8, cap50);
        put(&mut r, 0x14, 11, 8, 0x1); // 50G admin held something else before
        assert!(!pplm::offered(&r, s25) && !pplm::offered(&r, s50), "{cap25:#x}/{cap50:#x}");
        assert!(pplm::apply(&mut r, false), "10G/40G still set");
        assert_eq!(get(&r, 0x14, 3, 0), 0x1, "10G/40G: no FEC, as before");
        assert_eq!(get(&r, 0x14, 7, 4), 0, "25G left as it was ({cap25:#x}/{cap50:#x})");
        assert_eq!(get(&r, 0x14, 11, 8), 0x1, "50G left as it was ({cap25:#x}/{cap50:#x})");
    }
    // Both offer RS: both set, equal.
    let mut r = pplm_read();
    assert!(pplm::apply(&mut r, false));
    assert_eq!(get(&r, 0x14, 7, 4), get(&r, 0x14, 11, 8));
    assert!(pplm::offered(&r, s25) && pplm::offered(&r, s50));
}

#[test]
fn pplm_speed_fields() {
    assert_eq!(pplm::ID, 0x5023);
    assert_eq!(pddr::ID, 0x5031);
    assert_eq!(pplm::for_speed("10g").unwrap().name, "10g/40g");
    assert_eq!(pplm::for_speed("40g").unwrap().fec, "none");
    assert_eq!(pplm::for_speed("25g").unwrap().fec, "rs");
    assert_eq!(pplm::for_speed("100g").unwrap().fec, "rs");
    assert!(pplm::for_speed("1g").is_none());
    // The same standard as layout::PROTOS gives each speed.
    for p in PROTOS {
        if let Some(s) = pplm::for_speed(p.field) {
            assert_eq!(s.fec, p.fec.name(), "{}", p.media);
        }
    }
    // Every admin field lies inside the register and fields do not overlap.
    let mut seen = [0u32; pplm::LEN / 4];
    for s in pplm::SPEEDS {
        for (o, hi, lo) in [s.cap, s.admin] {
            assert!(o + 4 <= pplm::LEN && hi >= lo);
            let m = (((1u64 << (hi - lo + 1)) - 1) << lo) as u32;
            assert_eq!(seen[o / 4] & m, 0, "{} overlaps", s.name);
            seen[o / 4] |= m;
        }
        assert_eq!(s.want.count_ones(), 1, "{} is one-hot", s.name);
    }
    // fec_mode_active is a bitmask (adb), bit n = mode n.
    assert_eq!(pplm::active_name(0), "none");
    assert_eq!(pplm::active_name(0x1), "none");
    assert_eq!(pplm::active_name(0x2), "fc");
    assert_eq!(pplm::active_name(0x4), "rs");
    assert_eq!(pplm::active_name(0x80), "rs-544");
    assert_eq!(pplm::active_name(0x6), "several");
    assert_eq!(pplm::active_name(0x20), "other");
    // The admin values the driver writes name the same mode when active.
    for s in pplm::SPEEDS {
        assert!(pplm::active_is(s.want, s.fec), "{}", s.name);
    }
}

#[test]
fn report_line() {
    let cap = 1 << 29 | 1 << 28 | 1 << 27 | 1 << 13;
    let m = module();
    let mut r = Report {
        version: "0.2.0",
        nic: "0000:84:00.0 15b3:1015 ConnectX-4 Lx",
        port: 1,
        mac: [0x24, 0x8a, 0x07, 0x0a, 0x0b, 0x0c],
        modes: modes(cap, 1 << 29),
        up: true,
        module: Some(&m),
        // C2NR0Q2's 25G port after the write: running RS reads 0x4 (#8).
        fec: FecResult::Standard { cap: 0x7, admin: 0x4, active: Some(0x4) },
    };
    assert_eq!(
        r.to_string(),
        "stormnic-mlx5 0.2.0: 0000:84:00.0 15b3:1015 ConnectX-4 Lx port 1: MAC 24:8a:07:0a:0b:0c, \
         25GBASE-SR 25g, SFP28/SFP+ optical FS SFP-25GSR-85, fec rs (standard for 25GBASE-SR, running rs), link up"
    );
    // The link came up with another FEC than the one set: loud.
    r.fec = FecResult::Standard { cap: 0x7, admin: 0x4, active: Some(0x2) };
    assert!(r.to_string().contains(
        "FEC FAILED: standard rs for 25GBASE-SR set (PPLM 25g cap 0x7 admin 0x4), \
         but the link runs fc (fec_mode_active 0x2), link up"
    ));
    r.fec = FecResult::Failed("PPLM write refused");
    r.up = false;
    r.modes.oper = 0;
    r.module = None;
    assert_eq!(
        r.to_string(),
        "stormnic-mlx5 0.2.0: 0000:84:00.0 15b3:1015 ConnectX-4 Lx port 1: MAC 24:8a:07:0a:0b:0c, \
         25GBASE-SR/KR/CR 25g capable, FEC FAILED: standard rs for 25GBASE-SR/KR/CR not set: \
         PPLM write refused, no link"
    );
    r.fec = FecResult::Standard { cap: 0x7, admin: 0x4, active: None };
    assert!(r.to_string().ends_with("25g capable, fec rs (standard for 25GBASE-SR/KR/CR), no link"));
    r.modes.cap = 1 << 1;
    r.fec = FecResult::NoField;
    assert!(r.to_string().ends_with("1000BASE-KX 1g capable, fec none (standard for 1000BASE-KX), no link"));
    r.modes.cap = 0;
    assert!(r.to_string().contains("media unknown (PTYS names no protocol), FEC FAILED: no media"));
}

/// A PDDR read with page data written at page offsets (from 08h).
fn pddr_page() -> Vec<u8> {
    vec![0u8; pddr::LEN]
}
fn pp(r: &mut [u8], off: usize, hi: u32, lo: u32, v: u32) {
    put(r, 0x08 + off, hi, lo, v);
}

#[test]
fn troubleshooting_names_the_opcode_and_quotes_the_firmware() {
    let mut r = pddr_page();
    pp(&mut r, 0x04, 15, 0, 57);
    let msg = b"Signal not detected\0junk";
    r[0x08 + 0x0c..0x08 + 0x0c + msg.len()].copy_from_slice(msg);
    assert_eq!(
        diag::Troubleshooting(&r).to_string(),
        "PDDR troubleshooting: monitor_opcode 57 (signal not detected), firmware says \"Signal not detected\""
    );
    let r = pddr_page();
    assert_eq!(diag::Troubleshooting(&r).to_string(), "PDDR troubleshooting: monitor_opcode 0 (no issue observed)");
    assert_eq!(diag::Troubleshooting(&r[..4]).to_string(), "PDDR troubleshooting: short read (4 bytes)");
    assert_eq!(diag::Troubleshooting(&r[..4]).opcode(), None);
    for (op, s) in [(1, "port closed"), (3, "auto-negotiation"), (60, "no partner"), (14, "remote fault"), (1024, "unplugged"), (9999, "not in the adb")] {
        assert!(diag::monitor_opcode(op).contains(s), "{op}");
    }
}

#[test]
fn operation_page_fsms() {
    let mut r = pddr_page();
    pp(&mut r, 0x04, 31, 24, 2);
    pp(&mut r, 0x04, 23, 16, 2);
    pp(&mut r, 0x00, 23, 20, 4);
    pp(&mut r, 0x1c, 31, 16, 0x2);
    let s = diag::Operation(&r).to_string();
    assert!(s.starts_with("PDDR operation: phy_mngr_fsm_state 2 (Polling), eth_an_fsm_state 2 (ABILITY_DETECT), neg_mode_active 0 (not negotiated (force mode)), proto_active 0x4"), "{s}");
    assert!(s.contains("loopback_mode 0 (none)") && s.ends_with("fec_mode_active 0x2"), "{s}");
}

#[test]
fn link_down_page() {
    let mut r = pddr_page();
    pp(&mut r, 0, 3, 0, 2);
    pp(&mut r, 0, 7, 4, 2);
    pp(&mut r, 0x04, 7, 0, 7);
    assert!(diag::LinkDown(&r)
        .to_string()
        .starts_with("PDDR last link down: down_blame 2 (remote phy), down_intent 2 (unintentional), local_reason_opcode 7,"));
}

#[test]
fn module_monitors() {
    let mut r = pddr_page();
    pp(&mut r, 0x4c, 15, 0, 33012); // 3.3012 V
    pp(&mut r, 0x4c, 31, 16, 31 * 256 + 128); // 31.5 C
    pp(&mut r, 0x50, 31, 16, (-3i16) as u16 as u32); // rx lane 0
    pp(&mut r, 0x50, 15, 0, 5); // rx lane 1
    pp(&mut r, 0x60, 31, 16, 1);
    pp(&mut r, 0x70, 31, 16, 3000); // 6000 uA
    pp(&mut r, 0x9c, 15, 8, 0x1f);
    let mut u = pddr_page();
    pp(&mut u, 0x50, 31, 16, 5012);
    let s = diag::Monitors { dbm: &r, uw: Some(&u), lanes: 1 }.to_string();
    assert_eq!(
        s,
        "PDDR module: 3.3012 V, 31.5 C, monitor_cap_mask 0x1f, rx_power dBm-field [-3], tx_power dBm-field [1], \
         rx_power uW-field [5012], tx_power uW-field [0], tx_bias uA [6000], module_st 0 (reserved, CMIS only)"
    );
    let s = diag::Monitors { dbm: &r, uw: None, lanes: 2 }.to_string();
    assert!(s.contains("rx_power dBm-field [-3 5]") && !s.contains("uW"), "{s}");
    pp(&mut r, 0x4c, 31, 16, (-(5 * 256)) as i16 as u16 as u32);
    assert!(diag::Monitors { dbm: &r, uw: None, lanes: 1 }.to_string().contains(" -5.0 C"));
}

#[test]
fn module_flags() {
    let mut r = pddr_page();
    pp(&mut r, 0x10, 31, 24, 1);
    pp(&mut r, 0, 0, 0, 1);
    pp(&mut r, 0x04, 31, 24, 1);
    let s = diag::Flags(&r).to_string();
    assert!(s.starts_with("PDDR module flags (latched, bit per lane): rx_los 0x1 (rx_los_cap 1), tx_fault 0x1, tx_los 0x0"), "{s}");
}

#[test]
fn ptys_paos_pplm_pmlp() {
    let mut r = vec![0u8; 64];
    put(&mut r, 0x0c, 31, 0, 1 << 29 | 1 << 28 | 1 << 27);
    put(&mut r, 0x18, 31, 0, 1 << 29);
    put(&mut r, 0x04, 31, 28, 4);
    put(&mut r, 0, 29, 29, 1);
    let s = diag::Ptys(&r).to_string();
    assert!(s.starts_with(
        "PTYS: eth_proto_capability 0x38000000 (25GBASE-SR,25GBASE-KR,25GBASE-CR), eth_proto_admin 0x20000000 (25GBASE-SR), \
         eth_proto_oper 0x00000000 (none), ext cap/admin/oper 0x0/0x0/0x0, an_disable_cap 1, an_disable_admin 0, \
         an_status 4 (AN not performed, link down)"
    ), "{s}");

    let mut paos = [0u8; 16];
    put(&mut paos, 0, 11, 8, 1);
    put(&mut paos, 0, 3, 0, 2);
    let mut pl = vec![0u8; pplm::LEN];
    put(&mut pl, 0x10, 31, 0, 0x7771);
    put(&mut pl, 0x14, 31, 0, 0x0440);
    assert_eq!(
        diag::PaosPplm { paos: Some(&paos), pplm: Some(&pl) }.to_string(),
        "PAOS: admin_status 1 (up), oper_status 2 (down); PPLM raw: 0Ch 0x00000000 (fec_mode_active), \
         10h 0x00007771 (caps), 14h 0x00000440 (admins)"
    );
    assert_eq!(diag::PaosPplm { paos: None, pplm: None }.to_string(), "PAOS: not answered; PPLM: not answered");

    let mut m = vec![0u8; diag::PMLP_LEN];
    assert_eq!(diag::Pmlp(&m).to_string(), "PMLP: width 0 (unmapped: the port maps to no lane)");
    assert_eq!(diag::lanes(Some(&m)), 1);
    put(&mut m, 0, 7, 0, 1);
    put(&mut m, 4, 7, 0, 1);
    put(&mut m, 4, 19, 16, 0);
    assert_eq!(diag::Pmlp(&m).to_string(), "PMLP: width 1, lane 0: module 1 tx_lane 0 rx_lane 0");
    put(&mut m, 0, 7, 0, 4);
    assert_eq!(diag::lanes(Some(&m)), 4);
    assert_eq!(diag::lanes(None), 1);
    assert_eq!(diag::PMLP_ID, 0x5002);
}

/// A PPLM read: 10G/40G cap 0x1 admin `a40`, 25G cap `cap25` admin `a25`,
/// 50G the same as 25G (its admin must match), fec_mode_active `active`.
fn pplm_fec(a40: u32, cap25: u32, a25: u32, active: u32) -> Vec<u8> {
    let mut r = vec![0u8; pplm::LEN];
    put(&mut r, 0x10, 3, 0, 0x1);
    put(&mut r, 0x14, 3, 0, a40);
    put(&mut r, 0x10, 7, 4, cap25);
    put(&mut r, 0x14, 7, 4, a25);
    put(&mut r, 0x10, 11, 8, cap25);
    put(&mut r, 0x14, 11, 8, a25);
    put(&mut r, 0x0c, 23, 0, active);
    r
}

#[test]
fn fec_is_judged_at_the_speed_the_port_runs() {
    // #22, finding b246593e3eb0: a 40G-capable port running 25G. The
    // 10G/40G field holds its standard (none), the 25G field is still auto:
    // that is a failure at 25G, not a pass judged on the 40G field.
    let cap = 1 << 15 | 1 << 29; // 40GBASE-SR4, 25GBASE-SR
    let oper = 1 << 29;
    let r = pplm_fec(0x1, 0x7, 0x0, 0x0);
    assert_eq!(fec_now(Some(&r), &modes(cap, oper), true, None), FecResult::Admin { field: "25g", admin: 0, want: 0x4 });
    // With the 25G admin at RS it passes, with what the link runs.
    let r = pplm_fec(0x1, 0x7, 0x4, 0x4);
    assert_eq!(fec_now(Some(&r), &modes(cap, oper), true, None), FecResult::Standard { cap: 0x7, admin: 0x4, active: Some(0x4) });
    // No link: the capability's fastest, 40G, and its field.
    assert_eq!(fec_now(Some(&r), &modes(cap, 0), false, None), FecResult::Standard { cap: 0x1, admin: 0x1, active: None });
    // The 25G field offers no RS.
    let r = pplm_fec(0x1, 0x1, 0x0, 0x0);
    assert_eq!(fec_now(Some(&r), &modes(cap, oper), true, None), FecResult::NotOffered { field: "25g", fec: "rs", cap: 0x1 });
    // 25G offers RS, 50G does not (finding 8a117b461612): not set, and the
    // line names the 50G cap that kept it.
    let mut r = pplm_fec(0x1, 0x7, 0x0, 0x0);
    put(&mut r, 0x10, 11, 8, 0x3);
    assert_eq!(
        fec_now(Some(&r), &modes(cap, oper), true, None),
        FecResult::Unpaired { field: "25g", fec: "rs", cap: 0x7, partner: "50g", partner_cap: 0x3 }
    );
    // A refused read, and a speed with no field (1G).
    assert_eq!(fec_now(None, &modes(cap, oper), true, None), FecResult::Failed("PPLM read refused"));
    assert_eq!(fec_now(None, &modes(1 << 1, 1 << 1), true, None), FecResult::NoField);
}

#[test]
fn fec_failures_on_the_line() {
    let line = |fec| {
        Report { version: "0.2.0", nic: "n", port: 1, mac: [0; 6], modes: modes(1 << 15 | 1 << 29, 1 << 29), up: true, module: None, fec }
            .to_string()
    };
    let a = line(FecResult::Admin { field: "25g", admin: 0, want: 0x4 });
    assert!(a.contains("25GBASE-SR 25g, FEC FAILED: standard rs for 25GBASE-SR not set: 25g admin reads back 0x0, not 0x4, link up"), "{a}");
    let n = line(FecResult::NotOffered { field: "25g", fec: "rs", cap: 0x1 });
    assert!(n.contains("not set: the firmware offers no rs override for 25g (cap 0x1), link up"), "{n}");
    let u = line(FecResult::Unpaired { field: "25g", fec: "rs", cap: 0x7, partner: "50g", partner_cap: 0x3 });
    assert!(
        u.contains("not set: 25g and 50g admin must match, and the firmware offers no rs override for 50g (cap 0x3; 25g cap 0x7), link up"),
        "{u}"
    );
    assert!(FecResult::Unpaired { field: "25g", fec: "rs", cap: 7, partner: "50g", partner_cap: 3 }.failed());
    assert!(FecResult::Admin { field: "25g", admin: 0, want: 4 }.failed());
    assert!(!FecResult::NoField.failed());
}

#[test]
fn extended_protocols_name_what_table_108_cannot() {
    // Every bit once, highest speed first, each with a PPLM field that holds
    // the same standard (1G and below, and 5G, have none).
    for p in EXT_PROTOS {
        assert_eq!(EXT_PROTOS.iter().filter(|q| q.bit == p.bit).count(), 1, "bit {}", p.bit);
        match pplm::for_speed(p.field) {
            Some(s) => assert_eq!(s.fec, p.fec.name(), "{}", p.media),
            None => assert!(p.mbps <= 5_000, "{}", p.media),
        }
    }
    assert!(EXT_PROTOS.windows(2).all(|w| w[0].mbps >= w[1].mbps));

    // PTYS's four masks (adb: 08h, 0Ch, 20h, 24h).
    let mut r = vec![0u8; 64];
    for (off, v) in [(0x08, 1), (0x0c, 2), (0x20, 3), (0x24, 4)] {
        put(&mut r, off, 31, 0, v);
    }
    assert_eq!(Modes::read(&r), Modes { ext_cap: 1, cap: 2, ext_oper: 3, oper: 4 });

    // A 200G link only the extended mask names.
    let m = Modes { cap: 1 << 20, oper: 0, ext_cap: 1 << 12 | 1 << 9, ext_oper: 1 << 12 };
    let up = media(&m, true, None).unwrap();
    assert!(up.running);
    assert_eq!((up.to_string().as_str(), up.speed, up.field, up.fec), ("200GAUI-4/200GBASE-CR4/KR4", "200g", "200g-pam4x4", Fec::Rs544));
    // No link: the faster capability.
    let down = media(&m, false, None).unwrap();
    assert!(!down.running && down.speed == "200g");
    // Where Table 108 names the link, or as fast a capability, it does so:
    // a card this driver has run on reads as before.
    let m = Modes { cap: 1 << 29, oper: 1 << 29, ext_cap: 1 << 6, ext_oper: 1 << 6 };
    assert_eq!(media(&m, true, None).unwrap().to_string(), "25GBASE-SR");
    assert_eq!(media(&m, false, None).unwrap().to_string(), "25GBASE-SR");
}

#[test]
fn a_pam4_speed_whose_cap_cannot_list_the_standard_is_judged_by_the_link() {
    // The adb gives fec_override_cap_200g_4x bit 9 only.
    let m = Modes { ext_cap: 1 << 12, ext_oper: 1 << 12, ..Modes::default() };
    let mut r = vec![0u8; pplm::LEN];
    put(&mut r, 0x18, 15, 0, 0x200);
    assert!(!pplm::apply(&mut r, false), "left to the firmware");
    put(&mut r, 0x0c, 23, 0, 0x80);
    let line = |fec| Report { version: "0", nic: "n", port: 1, mac: [0; 6], modes: m, up: true, module: None, fec }.to_string();
    let f = fec_now(Some(&r), &m, true, None);
    assert_eq!(f, FecResult::Auto { field: "200g-pam4x4", active: Some(0x80) });
    assert!(!f.failed());
    let l = line(f);
    assert!(l.contains("200g, fec rs-544 (standard for 200GAUI-4/200GBASE-CR4/KR4, running rs-544), link up"), "{l}");
    // The low-latency FEC is not the standard.
    put(&mut r, 0x0c, 23, 0, 0x200);
    let l = line(fec_now(Some(&r), &m, true, None));
    assert!(l.contains("FEC FAILED") && l.contains("the link runs rs-ll-50g (fec_mode_active 0x200)"), "{l}");
    // An admin that holds it is reported as such.
    put(&mut r, 0x20, 15, 0, 0x200);
    assert_eq!(fec_now(Some(&r), &m, true, None), FecResult::Admin { field: "200g-pam4x4", admin: 0x200, want: 0x80 });
    // A cap that can list the standard and does not is a failure still.
    let m = Modes { ext_cap: 1 << 13, ext_oper: 1 << 13, ..Modes::default() };
    assert!(fec_now(Some(&vec![0u8; pplm::LEN]), &m, true, None).failed());
    // 100G on one lane runs the interleaved code.
    assert!(pplm::active_is(0x40, "rs-544") && pplm::active_is(0x10, "rs-544"));
    assert!(!pplm::active_is(0x4, "rs-544") && !pplm::active_is(0x40, "rs"));
}

#[test]
fn ptys_line_names_the_extended_masks() {
    let mut r = vec![0u8; 64];
    put(&mut r, 0x08, 31, 0, 1 << 12 | 1 << 6);
    put(&mut r, 0x20, 31, 0, 1 << 12);
    let s = diag::Ptys(&r).to_string();
    assert!(s.ends_with(", ext cap 200GAUI-4/200GBASE-CR4/KR4,25GAUI-1/25GBASE-CR/KR, ext oper 200GAUI-4/200GBASE-CR4/KR4"), "{s}");
}

const RX_BUF: u32 = 10 * 1024;

#[test]
fn port_mtu_is_raised_for_jumbo_and_kept_under_the_receive_buffers() {
    let mut r = [0u8; mtu::LEN];
    put(&mut r, 0x04, 31, 16, 10_000);
    put(&mut r, 0x08, 31, 16, 1522);
    put(&mut r, 0x0c, 31, 16, 1500);
    let p = mtu::Port::read(&r);
    assert_eq!(p, mtu::Port { max: 10_000, admin: 1522, oper: 1500 });
    assert_eq!(p.wanted(RX_BUF), Some(9022));
    let port = |max, admin, oper| mtu::Port { max, admin, oper };
    // Large enough already: left alone.
    assert_eq!(port(10_000, 9022, 9022).wanted(RX_BUF), None);
    assert_eq!(port(10_218, 9216, 9216).wanted(RX_BUF), None);
    // So large that a frame of it, by the reading that leaves the header
    // out, is over the receive buffer: brought down.
    assert_eq!(port(10_240, 10_240, 10_240).wanted(RX_BUF), Some(9022));
    assert!(9022 + mtu::WIRE <= RX_BUF);
    // A port that cannot: its most, once.
    assert_eq!(port(4096, 1522, 1522).wanted(RX_BUF), Some(4096));
    assert_eq!(port(4096, 4096, 4096).wanted(RX_BUF), None);
    // An empty answer writes nothing.
    assert_eq!(port(0, 0, 0).wanted(RX_BUF), None);
    assert!(port(12_000, 12_000, 12_000).overruns(RX_BUF));
    assert!(!port(10_240, 9022, 0).overruns(RX_BUF));
}

#[test]
fn packet_size_is_what_port_and_vport_both_pass() {
    let port = |admin, oper| mtu::Port { max: 10_000, admin, oper };
    assert_eq!(mtu::packet(Some(&port(9022, 9022)), 0), 9000);
    assert_eq!(mtu::packet(Some(&port(9022, 9022)), 9022), 9000);
    assert_eq!(mtu::packet(Some(&port(9216, 9216)), 0), 9000, "never more than the send buffers hold");
    // No operational MTU without a link: the configured one.
    assert_eq!(mtu::packet(Some(&port(9022, 0)), 0), 9000);
    // Either one too small limits it; ordinary packets always pass.
    assert_eq!(mtu::packet(Some(&port(9022, 4096)), 0), 4074);
    assert_eq!(mtu::packet(Some(&port(9022, 9022)), 1500), 1500);
    assert_eq!(mtu::packet(Some(&port(1500, 1500)), 0), 1500);
    assert_eq!(mtu::packet(Some(&port(0, 0)), 0), 1500);
    assert_eq!(mtu::packet(None, 0), 1500);
    // The vport follows the port's configured MTU; 0 is already the port's.
    assert_eq!(mtu::vport_wanted(0, &port(9022, 1500)), None);
    assert_eq!(mtu::vport_wanted(1500, &port(9022, 1500)), Some(9022));
    assert_eq!(mtu::vport_wanted(9022, &port(9022, 9022)), None);
    assert_eq!(mtu::vport_wanted(1500, &port(1522, 1522)), Some(1522));
}

#[test]
fn a_jumbo_frame_is_one_pointer_segment() {
    let frame = vec![0x55u8; (mtu::JUMBO + mtu::HEADER) as usize];
    let mut w = [0u8; wqe::MAX];
    assert_eq!(wqe::send(&mut w, 1, 9, &frame, 0xabcd, 0x4000), 2);
    assert_eq!(get(&w, 0x70, 30, 0) as usize, 9018 - wqe::INLINE_MAX);
}

/// A QSFP28 optic with an extended compliance code (page 0h 15:8).
fn qsfp28(code: u32) -> pddr::Module {
    let mut r = vec![0u8; pddr::LEN];
    put(&mut r, 0x8, 15, 8, code);
    put(&mut r, 0x8 + 0x4, 31, 28, 2);
    pddr::module(&r).unwrap()
}

/// A PPLM read whose 100G field offers none and RS, with an admin and an
/// active FEC.
fn pplm_100g(admin: u32, active: u32) -> Vec<u8> {
    let mut r = vec![0u8; pplm::LEN];
    put(&mut r, 0x10, 15, 12, 0x5);
    put(&mut r, 0x14, 15, 12, admin);
    put(&mut r, 0x0c, 23, 0, active);
    r
}

const ALL_100G: u32 = 1 << 20 | 1 << 21 | 1 << 22 | 1 << 23;

#[test]
fn the_100g_admin_follows_the_medium() {
    // #28: LR4 and ER4 have no FEC, SR4/CR4/KR4 RS, in one PPLM field.
    let cap = modes(ALL_100G, 0);
    for (code, none) in [(3, true), (4, true), (0, false), (2, false), (6, false), (7, false), (11, false), (23, false)] {
        let m = qsfp28(code);
        assert_eq!(long_reach(&cap, Some(&m)), none, "code {code}");
        let want = if none { 0x1 } else { 0x4 };
        // Whatever the admin held before (a swapped module).
        for before in [0, 0x1, 0x4] {
            let mut r = pplm_100g(before, 0);
            assert_eq!(pplm::apply(&mut r, long_reach(&cap, Some(&m))), before != want);
            assert_eq!(get(&r, 0x14, 15, 12), want, "code {code}");
            assert!(!fec_now(Some(&r), &cap, false, Some(&m)).failed(), "code {code}");
        }
    }
    // No module known: RS, unless LR4/ER4 is all the port can run.
    assert!(!long_reach(&cap, None));
    assert!(long_reach(&modes(1 << 23 | 1 << 16, 0), None));
    // A faster port with an LR4 module still gets its 100G field right.
    let fast = Modes { cap: ALL_100G, ext_cap: 1 << 12 | 1 << 9, ..Modes::default() };
    assert!(long_reach(&fast, Some(&qsfp28(3))));
    // Code 3 is 25GBASE-LR on an SFP28, and nothing with no module in.
    let mut m = qsfp28(3);
    m.identifier = 2;
    assert!(m.optic_100g().is_none());
    let mut m = qsfp28(3);
    m.cable_type = 4;
    assert!(m.optic_100g().is_none());
    // Only the 100G row differs, in its standard alone.
    for (a, b) in pplm::SPEEDS.iter().zip(pplm::speeds(true)) {
        assert_eq!((a.cap, a.admin), (b.cap, b.admin));
        assert_eq!(a.want != b.want, a.name == "100g");
    }
    // A cap without the no-FEC bit: left as it was, and said.
    let mut r = pplm_100g(0, 0);
    put(&mut r, 0x10, 15, 12, 0x4);
    assert!(!pplm::apply(&mut r, true));
    let f = fec_now(Some(&r), &cap, false, Some(&qsfp28(3)));
    assert_eq!(f, FecResult::NotOffered { field: LR4_FIELD, fec: "none", cap: 0x4 });
}

#[test]
fn a_long_reach_port_on_the_line() {
    let line = |modes: Modes, up, module: Option<&pddr::Module>, reg: &[u8]| {
        let fec = fec_now(Some(reg), &modes, up, module);
        Report { version: "0", nic: "n", port: 1, mac: [0; 6], modes, up, module, fec }.to_string()
    };
    let lr4 = qsfp28(3);
    let none = pplm_100g(0x1, 0x1);
    let l = line(modes(ALL_100G, 1 << 23), true, Some(&lr4), &none);
    assert!(l.contains("100GBASE-LR4 100g, QSFP28 optical, fec none (standard for 100GBASE-LR4, running none), link up"), "{l}");
    // The extended mask names lanes only; the module names the medium.
    let l = line(Modes { ext_cap: 1 << 9, ext_oper: 1 << 9, ..Modes::default() }, true, Some(&lr4), &none);
    assert!(l.contains("fec none (standard for 100GBASE-LR4, running none)"), "{l}");
    // No link: the medium it will run.
    let l = line(modes(ALL_100G, 0), false, Some(&lr4), &none);
    assert!(l.contains("100GBASE-LR4 100g capable") && !l.contains("FAILED"), "{l}");
    // No module known: PTYS's bit for a link, the RS media for a capability.
    let l = line(modes(ALL_100G, 1 << 23), true, None, &none);
    assert!(l.contains("fec none (standard for 100GBASE-LR4/ER4, running none)"), "{l}");
    let rs = pplm_100g(0x4, 0x4);
    let l = line(modes(ALL_100G, 0), false, None, &rs);
    assert!(l.contains("100GBASE-KR4/SR4/CR4 100g capable, fec rs (standard for 100GBASE-KR4/SR4/CR4)"), "{l}");
    // Single-mode, but not LR4: RS, though PTYS may give it LR4's bit.
    let l = line(modes(ALL_100G, 1 << 23), true, Some(&qsfp28(6)), &rs);
    assert!(l.contains("100G CWDM4 100g, QSFP28 optical, fec rs (standard for 100G CWDM4, running rs)"), "{l}");
    // RS on an LR4 link is not the standard, and is said.
    let l = line(modes(ALL_100G, 1 << 23), true, Some(&lr4), &rs);
    assert!(l.contains("FEC FAILED: standard none for 100GBASE-LR4 not set: 100g-lr4 admin reads back 0x4, not 0x1"), "{l}");
}

#[test]
fn base_t_ports_are_named_and_have_no_fec_field() {
    for (bit, name, speed) in
        [(26, "10GBASE-T", "10g"), (25, "1000BASE-T", "1g"), (24, "100BASE-TX", "100m"), (10, "10BASE-T", "10m"), (9, "SGMII-100M", "100m")]
    {
        let modes = modes(1 << bit, 1 << bit);
        // PPLM offers nothing: no failure, since there is nothing to set.
        let fec = fec_now(Some(&vec![0u8; pplm::LEN]), &modes, true, None);
        assert_eq!(fec, FecResult::NoField, "{name}");
        let l = Report { version: "0", nic: "n", port: 1, mac: [0; 6], modes, up: true, module: None, fec }.to_string();
        assert!(l.contains(&format!("{name} {speed}, fec none (standard for {name}), link up")), "{l}");
    }
    // Every 10G medium at once fits the list.
    let all = [2, 3, 4, 12, 13, 14, 26].iter().fold(0, |m, b| m | 1 << b);
    assert!(media(&modes(all, 0), false, None).unwrap().to_string().ends_with("/T"));
}
