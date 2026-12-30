# Changelog

## [Unreleased]

### 2026-12-30 (full audit: #29 to #34)
- **fix:** Doorbell records are written in one store; byte by byte the card could read a counter up to 255 too high (#29).
- **fix:** A NIC that does not shut down cleanly has bus mastering turned off, since no ExitBootServices handler is left for it (#30). Nothing is posted after a failed doorbell write; commands not sent after a timeout say so, in the trace, instead of "timed out" each; the PCI attributes go back on every early failure of `hca::open`; an ENABLE_HCA with no answer is a failure at once.
- **fix:** A send or receive queue that goes to error is reset and used again, up to 16 times (#31). `SNP.Reset` says DEVICE_ERROR when the send queue cannot be.
- **fix:** SNP (#32): `Shutdown` and `Initialize` forget the last user's transmit buffers; a frame that a caller refuses twice for its size is dropped, not kept in front of the others; `MCastIPtoMAC` refuses an IPv6 address that is not multicast.
- **fix:** The firmware's request to take pages back is answered, which also arms its next request (#33).
- **fix:** `Start` reads the FEC and the diagnosis before it publishes the SNP, so no SNP user can send a command in the middle of them (#34).
- **build:** sc-build of ed8e06f passed (check.sh, repro-check identical, 877fa936…).

### 2026-12-30 (#28)
- **fix:** A 100GBASE-LR4/ER4 or BASE-T port no longer reads `media unknown … FEC FAILED`: PTYS bits 9, 10 and 23 to 26, which PRM Rev 0.40 leaves out, are named. PPLM's 100G admin follows the medium: no FEC for an LR4 or ER4 QSFP28 (its compliance code, read before the port trains), RS for the rest. BASE-T has no PPLM field and nothing is set for it. Host tests in `test/layout.rs`; no card here has such a port.
- **build:** sc-build of 23bc14f passed (check.sh, repro-check identical, b7fbbca7…). stormbootx v0.54.0 pins 6d762b4 (#7, #9).

### 2026-12-29 (#7, #9, #17)
- **feat:** Jumbo frames (#7): the SNP reports `MaxPacketSize` 9000 where the port and the vport pass it. The port's admin MTU (PMTU) goes to 9022, or down to it where it would let in a frame longer than the 10 KiB receive buffers, the vport's follows, and send buffers are 9 KiB. After the link wait the packet size is what both pass less 22 bytes, 1500 to 9000; a refused register leaves the ordinary behaviour. The port line ends `SNP installed, MTU 9000`. `Transmit` builds its frame in a buffer of the child, no longer on the stack. Host tests in `test/layout.rs`. Not run on a card yet.
- **feat:** ConnectX-7, 8, 9, 10 (1021, 1023, 1025, 1027, 2101) and BlueField 1 to 4 (a2d2, a2d6, a2dc, a2df) are taken (#9). Speeds PRM Table 108 has no bit for (PAM4, 200G and up) are named from PTYS's extended masks, with their PPLM fields. A PAM4 speed whose capability field cannot list RS(544) is left to the firmware and judged by the FEC the link runs, so it is no false `FEC FAILED`. None of these cards has been run.
- **build:** sc-build of 6d762b4 passed (check.sh, repro-check identical, 105999f7…).
- **docs:** Work plan boxes that were done are ticked (#17); docs/spec/metal.md lists what waits on a run.

### 2026-12-29 (#15)
- **docs:** Work plan: 4c770f9 ships in stormbootx v0.53.1 (stormbootx#292). #15 stays open for one C2NR0Q2 boot with it, which has not happened yet.

### 2026-12-26 (#18)
- **docs:** Work plan: #18 closed (fix in since 2026-11-20, sc-build of 4c770f9 passed); #7, #9, #16 and #17 deferred by the owner.

### 2026-12-26 (#15)
- **fix:** ExitBootServices stops each function in a bounded time (`src/quiesce.rs`, `src/wait.rs`, host test `test/quiesce.rs`). Each command waits at most 1 s instead of 60 s, counted by the CPU's time-stamp counter (measured against Stall at `Start`), since the firmware has stopped its timer by then. DISABLE_HCA is no longer sent after an acknowledged panic TEARDOWN_HCA: `nic_interface` is set to `disabled` and read back for at most 100 ms. It is still sent after a refused teardown, and nothing is sent after a command that was not answered. Bus Master goes off by a PCI Command register write, not `PciIo.Attributes`. Likely cause of the two silent minutes in the Dell's ExitBootServices (stormkernel#1167), not measured yet. sc-build of 4c770f9 passed (check.sh, repro-check identical). Pin asked on stormbootx#292.

### 2026-11-21 (#21)
- **fix:** The PPLM 25G and 50G FEC admins are set as a pair, which the adb requires to hold the same value: both to RS when both caps offer RS, else neither is touched (`pplm::partner`, `pplm::offered`). Before this, a cap skew built a write with 25G RS and 50G auto, which the firmware may refuse whole. Such a port says `FEC FAILED: … not set: 25g and 50g admin must match, and the firmware offers no rs override for 50g (cap …; 25g cap …)` (`FecResult::Unpaired`). Host tests `pplm_sets_25g_and_50g_together_or_not_at_all` and cap-skew cases in `test/layout.rs` (finding 8a117b461612). sc-build of 343c359 passed (check.sh, repro-check identical). Pin asked on stormbootx#250.

### 2026-11-21 (#20)
- **fix (already in 5a56137, #19):** finding 3e1f2d6020a9, Start's rollback freeing the NIC after an ignored refused SNP uninstall. Start creates the ExitBootServices event before publishing the child, so no rollback follows a published child, and a child the firmware will not let go of is kept with its NIC and PCI I/O for `Stop` (`test/publish.rs`: `a_refused_uninstall_keeps_the_child_as_it_was`, `an_install_that_cannot_be_undone_keeps_the_child`). No code change.

### 2026-11-21 (#22)
- **fix:** host test helper `pplm_fec` no longer clashes with `pplm_read` (#24); sc-build of bb740a7 passed (check.sh), repro-check of c71015c reproducible. Pin asked on stormbootx#250.
- **fix:** `Cmdq::new` and `Eth::open` allocate their DMA buffers all or none (`DmaBuf::all`, `src/unwind.rs`, host test `test/unwind.rs`): a failed allocation frees the ones before it instead of leaking them (finding 0368e57226f3).
- **fix:** `scripts/repro-check.sh`: an image with no embedded path (grep's status 1) reaches the byte comparison; the listing no longer risks SIGPIPE under pipefail; a real failure still stops it (289b417c50a6).
- **fix:** Optional register reads (the diagnosis' PDDR pages, PTYS/PAOS/PPLM/PMLP, PMTU, the PDDR module page) go through `try_exec`: a refusal is a trace line and `not answered`, never an alarm (7a31e5a3418d).
- **fix:** The FEC on the line is judged after the link wait at the speed the port runs (`eth_proto_oper`), else the fastest it can (`layout::fec_now`, tested in `test/layout.rs`): a 40G-capable port at 25G is checked on the 25G field. New `FEC FAILED` forms name the field: `… not set: 25g admin reads back 0x0, not 0x4` and `… offers no rs override for 25g (cap 0x1)` (b246593e3eb0).

### 2026-11-21 (#19)
- **fix:** clippy `explicit_auto_deref` in `Child::install` (#23); sc-build of e2b23d3 passed. Pin asked on stormbootx#250.

### 2026-11-20 (#19)
- **fix:** The child handle is published and withdrawn all or nothing (`src/publish.rs`, host test `test/publish.rs`). Device path and SNP go in and out together (Install/UninstallMultipleProtocolInterfaces); a refused uninstall leaves the child published, its `WaitForPacket` open and `BY_CHILD_CONTROLLER` reopened, and it is never freed (finding aa46b24c4f4f). A failed `BY_CHILD_CONTROLLER` open now fails the install, undoing it (5d95b0b4f0e3). `Start` creates the ExitBootServices event before publishing the child, so no rollback follows a published child; a half-published child that cannot be removed is kept with its NIC for `Stop`.
- **fix:** `WaitForPacket`'s notify function drains the receive CQ only, no EQ: page requests and port changes run firmware commands, which stay in `Receive`/`GetStatus`. `Receive` and `WaitForPacket` polling the CQ (findings f8d23c18e243, 7fcd645f1d79) has been in since 9d86045 (#12).

### 2026-11-20 (#18)
- **fix:** `give_pages` no longer frees the pages it offered when MANAGE_PAGES times out or its doorbell write fails: the firmware may hold them or take them later, so they are kept as lent and freed only when returned (finding 21b5b4e705e4). Only a delivery/command status or an unsent command frees them. `cmd::Error` moved to `src/cmderr.rs` with `refused()`, host-tested (`test/cmderr.rs`).

### 2026-11-18 (docs refresh)
- **docs:** README/CLAUDE.md brought to the code since 2026-11-11: forge1 also has a card, #15 (unbounded quiesce wait) and #7 (MaxPacketSize 1500 until jumbo) named, stale pin note and report-section wording fixed. No doc promises what the code lacks beyond the open issues #7/#9/#15.

### 2026-11-15 (#12, verified)
- **docs:** #12 closed: the receive fix (9d86045, `Receive`/`WaitForPacket` drain the CQ) took DHCP leases on metal,
  serial 14 on C2NR0Q2 and forge1 :81 (stormbootx#216); work plan marks it done.

### 2026-11-15 (#1)
- **docs:** `docs/spec/metal.md`: the HW-CHECKs the first metal runs settle (serial 12/14 on C2NR0Q2 and forge1,
  ConnectX-4 Lx); README's hardware table names the runs.
- **docs:** Work plan: #1 done (bind, link, TX/RX on metal, pinned); stormbootx#73 told.
- **chore:** `TESTED` = 15b3:1015, so its bind no longer traces "has not been run with this driver yet".

### 2026-11-15 (#13)
- **docs:** Work plan: #13 pinned in stormbootx (bdd4375); forge1 :80 links since the owner moved its cable (switch
  ports at fault). The diagnosis lines wait on a verbose `stormbootx-mlx5test` boot of forge1, where they are traced.

### 2026-11-14 (#8, verified)
- **docs:** fec.md HW-CHECK 5 answered from metal (32ddb3f): `fec_mode_active` 0x4 on a 25G RS link; every linked
  ConnectX-4 Lx port on C2NR0Q2 and forge1 ran the standard RS. #8 closed; forge1 :80's missing link is #13.

### 2026-11-14 (#13)
- **feat:** Under a port with no link after bring-up, the card's own account of why, one line per register group:
  PDDR troubleshooting (`monitor_opcode` named per the adb, and the firmware's status message), operation info
  (`phy_mngr_fsm_state`, `eth_an_fsm_state`, `neg_mode_active`, link-enabled masks, `loopback_mode`, FEC
  request/active), last link-down info (blame, intent, reason opcodes), module monitors (V, C, rx/tx power per lane
  in both of the page's units, bias), latched module flags (rx_los, tx_fault, CDR LOL, power alarms), PTYS
  cap/admin/oper with `an_status`/`an_disable_*`, PAOS, PPLM raw and PMLP's lane map. A linked port's line stays
  one line; its diagnosis goes to the trace. Layouts from mstflint's adb (docs/spec/linkdiag.md). For forge1 84:00.0.

### 2026-11-14 (#12)
- **fix:** `SNP.Receive` and `WaitForPacket`'s notify drain the EQ and CQs themselves; `Initialize`'s stale-frame
  drop covers the CQ too. Before, only `GetStatus` moved completions into the receive queue, and stormbootx calls it
  only before a transmit, so each DHCP OFFER reached smoltcp after the next DISCOVER (every 2 s) had changed the
  xid, and was dropped: no lease on C2NR0Q2 or forge1. g16's microdns logged every DISCOVER and offered each at once.

### 2026-11-14 (#8, metal)
- **fix:** `fec_mode_active` is decoded as the bitmask the adb says it is (bit n = mode n, bit 2 RS), not as the
  enum's index. 09b0615 on C2NR0Q2's 25G ConnectX-4 Lx ports printed `FEC FAILED: … but the link runs other`:
  a value no 25G index explains, and bit 2 is RS.
- **feat:** The port line's FEC FAILED for a running mode carries the raw PPLM values (`PPLM 25g cap … admin …`,
  `fec_mode_active …`), read after the link wait; PAOS admin/oper is traced after the down/up.

### 2026-11-14 (#1)
- **docs:** Work plan: stormnic-mlx5 09b0615 asked for as the stormbootx pin (stormbootx#202); #1 waits on that pin and the canary boot.

### 2026-11-14 (#8)
- **feat:** The standard FEC at bind: PPLM (0x5023) is read, each speed's `fec_override_admin` set to its IEEE
  standard where `fec_override_cap` offers it (10G/40G none, 25G/50G/100G RS, PAM4 RS-544), written and read back;
  the port is taken down and up (PAOS) if it was already up. The port line gives the module (PDDR 0x5031 page 3),
  `fec rs (standard for …, running rs)` from `fec_mode_active`, or `FEC FAILED: …` (also an alarm).
- **docs:** `docs/spec/fec.md`: PPLM and PDDR layouts from Mellanox's PRM register database in mstflint (BSD
  terms; owner: "take it mellanox docs"), the adb bit numbering checked against PRM Rev 0.40. NOTICE and the
  crate's source rule say so.

### 2026-11-13 (#8)
- **feat:** One console line per port: driver, PCI location, MAC, media and speed from PTYS (`eth_proto_oper` when
  up, else the fastest of `eth_proto_capability`), FEC and link. `layout::PROTOS` names every PRM Table 108 protocol
  with its speed and IEEE 802.3 standard FEC (25G/50G/100G RS, 1G/10G/40G none), host-tested. The FEC is not set yet
  (PPLM is not in PRM Rev 0.40; owner decision on #8), so the line says `FEC FAILED: standard … not set: …`. Speeds
  are now lower case (`25g`).

### 2026-11-13
- **docs:** Work plan: #1 is P0 (owner, 2026-11-14). The driver must set the standard FEC per media/speed at bind and
  report driver, speed, FEC and link per port, with no FEC config from stormbootx (replaces #8's `StormnicFec`). The
  public PRM Rev 0.40 has no PPLM (FEC) register, so that waits on an owner decision about the layout's source (#1, #8).
  The first metal run comes by canary promotion of the rustnic medium to C2NR0Q2, then forge1.

### 2026-11-11
- **docs:** Refreshed from the code since 2026-11-04: no source change since 66de545, so README, `docs/spec/` and
  CLAUDE.md already match. No promise without code found, so no issue filed. #1 still waits on the Dell's boot.

### 2026-11-04
- **docs:** Work plan: stormbootx#131 is done (v0.37.0, pin 66de545, test medium `stormbootx-mlx5test`), and #1 now
  waits on the Dell's boot of that medium (#1).
- **docs:** Refreshed from the code since 2026-10-14: README, `docs/spec/datapath.md` and CLAUDE.md already match the
  10 KiB receive buffers, software drop over 1518, PMTU trace and the FlexBoot decline; README line wrap fixed. No
  promise without code found, so no issue filed.
- **fix:** Receive buffers are 10 KiB, and a frame over 1518 bytes is dropped in software and logged once. The Dell's
  network is jumbo and the vport promiscuous: a frame over the 2 KiB buffer was a Local_Length error, which takes the RQ
  to ERR for good. PMTU goes to the trace for the first hardware run (#1).
- **fix:** The image is byte-reproducible: link with `/DEBUG:NONE`, as stormbootx's nic-drivers build does (#6).
- **docs:** The R230's ConnectX-4 Lx carries FlexBoot, so the driver binds there only with stormbootx#131 or
  stormcentral#552's BIOS job (#2).

### 2026-10-10
- **feat:** UEFI SNP driver for mlx5 (#1): driver binding for 15b3:1013/1015/1017/1019/101b/101d/101f (PFs, checked
  against pci.ids 2026.10.09), command queue (PRM 7.14), HCA bring-up and teardown (PRM 8.2/8.3), one SQ/RQ pair
  with a direct TIR and a match-all NIC RX flow entry, EFI_SIMPLE_NETWORK_PROTOCOL on a child handle.
- **docs:** CLAUDE.md work plan; `docs/spec/` notes from the public ConnectX-4 PRM Rev 0.40.

### 2026-10-07
- **chore:** repository created (owner: low priority, paused)
