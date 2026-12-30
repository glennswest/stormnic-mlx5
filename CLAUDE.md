# CLAUDE.md — stormnic-mlx5

A `no_std` UEFI driver giving firmware an `EFI_SIMPLE_NETWORK_PROTOCOL` for
Mellanox ConnectX-4 and later and BlueField Ethernet (the Linux `mlx5` family). It is
loaded by stormbootx from `\stormboot\drivers` on its rustnic media, on
machines whose firmware has no UEFI driver for the NIC. The first target is
the Dell R230 test machine (C2NR0Q2), which carries a ConnectX-4 Lx
(MT27710 family, 15b3:1015). **Its card firmware carries FlexBoot**, Mellanox's
UEFI driver, which holds the NIC, so this driver declines there (#2) until
stormbootx#131 (`prefer_media_drivers = mlx5`, take-over) or stormcentral#552's
BIOS job (the card's option ROM off) removes FlexBoot. stormbootx v0.37.0 has
the former, on its test medium only so far. Read README.md first.

Read the cross-project rules in `../CLAUDE.md` first. In particular, **build
with `sc-build` after pushing, never on this VM and never as root**, and
scratch files go in `tmp/`.

## Rules for this crate

- **Written from the public PRM only:** *Mellanox Adapters Programmer's
  Reference Manual (PRM) Supporting ConnectX-4 and ConnectX-4 Lx*, Rev 0.40,
  MLNX-15-4845 (2016), published by NVIDIA at
  `https://network.nvidia.com/files/doc-2020/ethernet-adapters-programming-manual.pdf`.
  Cite PRM sections/tables in code (`PRM 7.14.1`, `PRM Table 95`). Never
  translated from Linux mlx5 or iPXE golan/flexboot (GPL); the crate is MIT.
  `NOTICE` acknowledges the PRM. Download it into `tmp/prm/` to read it (it
  is not committed). Rev 0.40 has no opcode for anything after chapter 12;
  anything it does not settle is a hardware check (docs/spec/connectx4.md §HW).
  Registers Rev 0.40 lacks (PPLM, PDDR) come from **Mellanox's own PRM register
  database in mstflint** (`tools_layouts/adb/prm/hca/ext/register_access_table.adb`,
  GPL-2.0 or OpenIB.org BSD, taken under BSD; owner on #8, 2026-11-14: "take it
  mellanox docs, no exception needed"). Cite the adb node (`pplm_reg_ext`) as a PRM
  section is cited; see docs/spec/fec.md.
- It is a *driver*: an EFI boot-service driver (subsystem 11) that installs
  `EFI_DRIVER_BINDING_PROTOCOL`. stormbootx loads it, then connects controllers.
- A platform's own driver must win: Supported tries a `BY_DRIVER` open of the
  NIC's PciIo and declines if anyone holds it.
- Console (`src/console.rs`, as stormnic-mlx4#16 / stormnic-ixgbe#22):
  `trace!` for the bring-up trace (printed only when verbose: EFI variable
  `StormnicVerbose` or `--features verbose`; else kept in a 16-line ring that
  a failure replays), `say!` for the one line per NIC and every warning,
  `alarm!` for failures. Never `uefi::println!` directly.

## Build

```bash
sc-build 'cargo build --locked --release --target x86_64-unknown-uefi && scripts/pe-subsystem.sh "${CARGO_TARGET_DIR:-target}"/x86_64-unknown-uefi/release/stormnic-mlx5.efi && scripts/test-host.sh'
```

`Cargo.lock` is committed; keep `--locked`. Zero warnings: `[lints.rust]
warnings = "deny"` and clippy `-D warnings` (`scripts/check.sh`).

## How it ships

No golden of its own. stormbootx's `scripts/build-nic-drivers.sh` builds it
from a pinned `STORMNIC_MLX5_REF` (stormbootx#73), and the
`stormbootx-rustnic` media carries `stormnic-mlx5.efi`.

## Test

Host tests: `scripts/test-host.sh` (UEFI-independent decoding: command errors that free memory, mailbox
signatures, PAS layout, CQE/opcode decoding, PTYS speeds).

Hardware: only the Dell (C2NR0Q2) and forge1 have the card; no pve VM can present it.
A run is booting the rustnic medium (or a stick) on the Dell — the master's
job, coordinated on the issue (the Dell is held for shelf work, but a
stormbootx boot test does not touch the shelf).

## Version

`Cargo.toml` → `package.version`. Current: `v0.1.0` (unreleased).

## Work plan

#1 — bind, link, transmit/receive; pinned in stormbootx's nic-drivers (P1, owner 2026-10-10).

- [x] Crate scaffold from stormnic-mlx4's shape (binding, PciIo, DMA, console/trace, verbose switch,
      reproducible build), PCI IDs checked against pci.ids.
- [x] Command interface (PRM 7.14, 8.2): init segment, cmdq, mailboxes + signatures, polling.
- [x] Bring-up: ENABLE_HCA, ISSI, pages (QUERY/MANAGE_PAGES), QUERY_HCA_CAP, INIT_HCA, teardown. SET_HCA_CAP
      is not needed: the defaults are used as read.
- [x] Objects: UAR, PD, transport domain, reserved LKey, EQ (pages/port events), CQ×2, TIS, SQ, RQ, TIR,
      NIC RX flow table + group + match-all entry → TIR, vport context (MAC, promisc), PAOS/PTYS link.
- [x] SNP on a child handle: Transmit/Receive/GetStatus, ExitBootServices teardown.
- [x] Spec notes `docs/spec/` (cmd.md, datapath.md, steering.md: PRM tables per step, HW-CHECKs).
- [x] Docs say the R230 has FlexBoot (#2).
- [x] The g16 network is jumbo (switch 9216): a frame over the RQ's scatter size is a Local_Length error that
      takes the RQ to ERR for good (PRM 7.12.7), so RX buffers hold any frame the port can pass; oversize frames
      are dropped in software. PMTU traced for the first run.
- [x] sc-build passes (subsystem 11, no warnings, host tests, reproducible image): 66de545.
- [x] stormbootx build with this driver, and a way past FlexBoot: stormbootx#131 done in v0.37.0 (pin 66de545,
      `prefer_media_drivers = virtio,mlx5` on the verbose test medium `stormbootx-mlx5test`). No source change here
      since 66de545, so the pin is current.
- [x] **P0 (owner, 2026-11-14), done: serial 12 and 14 (#1 closed).** The first metal run comes by canary promotion (the master's): the rustnic medium with
      this driver and its take-over goes canary-only to C2NR0Q2's MAC, then forge1's. Its console is posted on #1.
- [x] **FEC at bind (owner, 2026-11-14; #8):** the standard FEC per media/speed (25G/50G/100G RS, 10G/40G none, PAM4
      RS-544) via PPLM (read-modify-write, read back, PAOS down/up if it was up), module from PDDR, one line per port
      (driver, BDF, MAC, PTYS media/speed, module, FEC, link; `FEC FAILED: …` loud). Layouts from mstflint's adb
      (owner: Mellanox docs), docs/spec/fec.md. Its HW-CHECKs come with the first metal run.
  - [x] Pin the commit in stormbootx (`STORMNIC_MLX5_REF`): 09b0615 asked for on stormbootx#202 (2026-11-14; sc-build passed).
        (stormbootx has since pinned d11b572; see #1 below.)
  - [x] **Verified on metal, #8 closed (32ddb3f, serial 12):** `fec rs (standard for 25GBASE-SR, running rs)` on
        C2NR0Q2 02:00.0/.1 and forge1 84:00.1; forge1 84:00.0 has RS and no link → #13.
  - [x] First metal run (09b0615, C2NR0Q2): binds, PPLM written, PDDR module read, links up; the line said
        `FEC FAILED … runs other`: `fec_mode_active` is a bitmask (adb), read as an index. Fixed (#8): bitmask
        decode, raw PPLM/fec_mode_active values on the line. Re-pin in stormbootx after sc-build.
  - [x] **#12 closed (verified on metal, serial 14):** No DHCP lease over this driver's SNP on C2NR0Q2 (frames come in, none accepted): #1's P0, the receive path.
    #12, how it was found (2026-11-14): microdns g16 logged all 60 of forge1's DISCOVERs, each offered at once, so TX
    is sound. `SNP.Receive` never drains the receive CQ; only GetStatus does, and stormbootx calls GetStatus only
    before a transmit. So OFFER n reaches smoltcp after DISCOVER n+1 has changed the xid, and is dropped. Fix:
    Receive and WaitForPacket poll the CQ themselves. Done in 9d86045 (sc-build passed); pin asked on stormbootx#216;
    waits on that pin and the master's canary boot for `leased` on an mlx5 port.
- [x] **#13 (closed 2026-11-15; its lines on metal are #16) (P0, owner 2026-11-14: "get the driver to tell us why :80 is down"):** forge1 84:00.0 has no link
      (RS set, QSFPTEK optic read; down under FlexBoot too), :81 is up. Under a port with no link, print the card's
      own account, one line per register group: PDDR troubleshooting (monitor_opcode + firmware message), operation
      info (phy_mngr/eth_an FSMs, neg mode, loopback), link-down info, module monitors (V, C, rx/tx power, bias) and
      latched flags (rx_los, tx_fault, …), PTYS cap/admin/oper + an_status/an_disable, PAOS, PPLM raw, PMLP lanes.
      Layouts from mstflint's adb (docs/spec/linkdiag.md). A linked port: the same lines in the trace only.
      Done in 2aab9db + d11b572 (sc-build passed, check.sh, 24+3 host tests); pin asked on stormbootx#218 (2026-11-14).
      Waits on that pin and a forge1 boot; then write the diagnosis (port/optic/fibre/far end/bring-up) on #13.
      Pinned (stormbootx bdd4375). Cause found by hand (owner, cables moved): the Dell switch's ports, not the card;
      :80 links now (forge1 02:26Z 2026-11-15, mlx5@9d86045, running rs). With no unlinked port left, the lines
      show only in the trace: wait-hardware for forge1 on the verbose `stormbootx-mlx5test` (mlx5@d11b572).
      (#12 is proven on metal: serial 14, mlx5@9d86045, leased on C2NR0Q2 and forge1 :81, stormbootx#216.)
- [x] **Bind, link, TX/RX proven on metal (serial 14, mlx5@9d86045):** C2NR0Q2 and forge1 lease, claim, attach the
      NVMe/TCP namespace and start the bootloader over this driver; forge1 02:24Z 2026-11-15 leases on :80 with both
      ports up and hands off to Linux. Pinned in stormbootx (d11b572).
- [x] HW-CHECKs a working bring-up settles in `docs/spec/metal.md`, `TESTED` = 15b3:1015, README table (e3b442b,
      sc-build passed). Values only a verbose trace shows wait on #16's verbose forge1 boot.
- [x] Said on stormbootx#73 (2026-11-15) that it passes, for the default `STORMNIC_DRIVERS`; #1 closed.

- [x] **#18 (P1, review finding 21b5b4e705e4):** keep MANAGE_PAGES pages on a timeout / failed doorbell
      (`Error::refused`, `src/cmderr.rs`, host test `test/cmderr.rs`). sc-build of 4c770f9 passed; closed 2026-12-26.

- [x] **#19 (P1, review):** child install/uninstall all or nothing (aa46b24c4f4f, 5d95b0b4f0e3): path + SNP by
      Install/UninstallMultipleProtocolInterfaces, a failed BY_CHILD open fails the install, a child the firmware
      will not let go of is kept (never freed), the ExitBootServices event before the child; the order in UEFI-free
      `src/publish.rs`, host test `test/publish.rs`. Receive polls the CQ since 9d86045 (f8d23c18e243, 7fcd645f1d79);
      WaitForPacket's notify polls the receive CQ only (no firmware command in a notify function).
      Done in 5a56137 + e2b23d3 (sc-build passed, 24+3+6 host tests); pin asked on stormbootx#250.

- [x] **#22 (P3, review, 4 minor):** DMA buffers all or none in `Cmdq::new`/`Eth::open` (0368e57226f3,
      `src/unwind.rs`, `test/unwind.rs`); `repro-check.sh` reaches `cmp` with no embedded path (289b417c50a6);
      diagnosis/optional register reads quiet (7a31e5a3418d); FEC judged at the speed the port runs, after the link
      wait (b246593e3eb0, `layout::fec_now`, `test/layout.rs`).
      Done in c824edd, cd068ee, 32a7434, c71015c + bb740a7 (test helper name clash, #24); sc-build passed
      (check.sh: 26+3+3+6+3 host tests; repro-check: identical images, f32cb637…). Pin asked on stormbootx#250.

- [x] **#20 (P1, review 3e1f2d6020a9):** Start's rollback ignored a refused SNP uninstall and freed the NIC. Already
      fixed by #19 (5a56137): the ExitBootServices event comes before the child, so nothing is rolled back after it is
      published; a kept child keeps its NIC. Checked by sc-build of main (host test `test/publish.rs`).

- [x] **#21 (P1, review 8a117b461612):** PPLM 25G/50G admins as a pair (adb: same value): both RS when both caps offer
      it, else neither; `FecResult::Unpaired` on the line. `src/layout.rs` (`pplm::partner`/`offered`), `test/layout.rs`
      cap-skew cases. Done in 343c359 (sc-build passed: check.sh 27+3+3+6+3 host tests; repro-check identical, c84ea2f0…).
      Pin asked on stormbootx#250. HW-CHECK: the ConnectX-4 Lx 50G cap offers RS like 25G (else the line says Unpaired).

- [ ] **#15 (P1):** ExitBootServices bounded (`src/quiesce.rs`, `src/wait.rs`, `test/quiesce.rs`; docs/spec/cmd.md
      4.3): 1 s a command by the TSC, no DISABLE_HCA after an acknowledged panic TEARDOWN_HCA, `nic_interface`
      disabled, Bus Master off by config write. Done in 4c770f9 (sc-build passed: check.sh, repro-check identical,
      7376b398…); pinned and shipped in stormbootx v0.53.1 (stormbootx#292, `golden-stormbootx-rustnic-682c13b2c363b06e`,
      2026-12-29). No code left. Open for one C2NR0Q2 boot of it (`wait-hardware` asked): both ports up after it, and
      the kernel log's milliseconds for the call (stormkernel#1167: 2 to 2.4 min before). The promotion to the Dell's
      stick waits on the owner's override (stormbootx#289).

- [ ] **#7 (P2):** jumbo frames. Port admin MTU 9022 by PMTU (brought down where it lets in more than the 10 KiB
      receive buffers), vport MTU with it, 9 KiB send buffers, `MaxPacketSize` = what both pass − 22, 1500 to 9000
      (`layout::mtu`, `eth::set_mtu`/`settle_mtu`, `test/layout.rs`; docs/spec/cmd.md 6.21). Done in 46905aa + 6d762b4 (sc-build passed: check.sh, repro-check identical, 105999f7…).
      Pinned in stormbootx v0.54.0 (stormbootx#299).
      Left: one C2NR0Q2 boot of it with `mtu 9000`.
- [x] **#9 (P3):** ConnectX-7 to 10 and BlueField IDs, PTYS's extended speeds, PPLM's PAM4 fields and the caps that
      cannot list their standard (docs/spec/fec.md 2.1, 4). Done in 46905aa + 6d762b4 (sc-build passed: check.sh, repro-check identical, 105999f7…); closed. The pin (stormbootx#299) must widen stormbootx's
      `MLX5_TAKE_OVER` with it (`same_ids`). No machine here has such a card.
- [x] **#17 (P3):** this plan's stale boxes.
- [x] **#28:** PTYS bits 9, 10, 23 to 26; the 100G admin follows the module (LR4/ER4 none, else RS): `layout::long_reach`,
      `pddr::Module::optic_100g`, docs/spec/fec.md 5. Done in 23bc14f (sc-build passed: check.sh, repro-check
      identical, b7fbbca7…); closed. No machine here has such a port.
- [x] **#29 to #34 (full audit, 2026-12-30):** one-store doorbell records, bus mastering off after an unclean close, queue
      reset after an error, SNP buffers and sizes, negative page requests, no command after the SNP is published.
      Done in ed8e06f (sc-build passed: check.sh, repro-check identical, 877fa936…); closed. Not run on a card: the first
      boot of a pin with it (stormbootx#300) must still lease, attach and hand off as before.
- [ ] **#16, #26 (P2):** no code; hardware boots asked (docs/spec/metal.md, "Waiting on a run").

Open: #7, #15, #16, #26, each for a hardware boot; no code left in any.
