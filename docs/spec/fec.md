# FEC, module and the per-port line (#8)

The owner's rule (2026-11-14, #1/#8): the driver sets the IEEE 802.3 standard
FEC for the port's media and speed itself, with no configuration and nothing
from stormbootx, and reports driver, speed, FEC and link per port. Owner on
#8: "take it mellanox docs, no exception needed".

## Sources

- PRM Rev 0.40 (MLNX-15-4845): PTYS (11.1.2, Tables 107/108), PAOS
  (11.1.3, Tables 109/110). It has no PPLM and no PDDR.
- **Mellanox's PRM register database as published in mstflint**
  (github.com/Mellanox/mstflint, `tools_layouts/adb/prm/hca/ext/register_access_table.adb`,
  `<info source_doc_name="NIC_PRM_internal" source_doc_version="0.0.65j"/>`),
  Mellanox Technologies, under GPL-2.0 **or the OpenIB.org BSD licence** (its
  `LICENSE`); this crate takes it under the BSD terms (NOTICE). It is the PRM's
  own register tables in machine-readable form: register IDs (`selected_by`
  enum of the access-register union: `PPLM=0x5023`, `PDDR=0x5031`, and PTYS
  0x5004 / PAOS 0x5006 as Rev 0.40), field offsets, sizes and enum values.
  Nodes used: `pplm_reg_ext`, `pddr_reg_ext`, `pddr_module_info_ext`.
  Nothing comes from Linux mlx5 or iPXE. Downloaded to `tmp/mstflint/` to read.
- NVIDIA's WinOF-2 user manual ("Management Utilities") describes PPLM only
  in general terms (a `cap` and an `admin` field per speed), which agrees.

### 1. The adb's bit numbering, checked

An adb `offset="0xB.b" size="0x0.n"` is byte B (a big-endian dword) and bits
b+n-1..b counted from the dword's LSB, the PRM's own numbering: adb PAOS
`oper_status` 0x0.0/4 = PRM 3:0, `admin_status` 0x0.8/4 = 11:8,
`local_port` 0x0.16/8 = 23:16; PTYS `eth_proto_capability` 0xC, `eth_proto_oper`
0x24 (Tables 108/110). So `layout::put/get(b, B, b+n-1, b)` takes the adb as is.

## 2. PPLM — Port Phy Link Mode, 0x5023, 0x80 bytes (`pplm_reg_ext`)

| Offset | Bits | Field | Values |
|---|---|---|---|
| 00h | 23:16 | local_port | index |
| 0Ch | 23:0 | fec_mode_active (RO) | **bitmask** (adb: "Active FEC (bitmask)"): bit n = enum mode n — bit 0 none, 1 Firecode, 2 RS(528), 3 LL RS, 7 RS(544) KP4, 9 consortium LL 50G RS, … (the same bits as cap/admin) |
| 10h | 3:0 / 7:4 / 11:8 / 15:12 | fec_override_cap_10g_40g / _25g / _50g / _100g (RO) | bit0 no FEC, bit1 Firecode, bit2 RS (100G: bit1 reserved) |
| 14h | 3:0 / 7:4 / 11:8 / 15:12 | fec_override_admin_… (RW) | one-hot as the cap; 0 = auto (firmware's choice) |
| 14h | 19:16 | fec_override_admin_56g | left as read |
| 18h | 15:0 / 31:16 | fec_override_cap_200g_4x / _400g_8x | 16-bit masks |
| 1Ch | 15:0 / 31:16 | fec_override_cap_50g_1x / _100g_2x | |
| 20h | 15:0 / 31:16 | fec_override_admin_200g_4x / _400g_8x | bit7 RS(544,514), bit9 RS(272,257+1) |
| 24h | 15:0 / 31:16 | fec_override_admin_50g_1x / _100g_2x | same |

adb: "25g_fec_override_admin and 50g_fec_override_admin must be set with the
same value" (both RS here). So the driver sets them as a pair (`pplm::partner`,
`pplm::offered`; finding 8a117b461612, #21): both to RS when both caps offer
RS, else neither is touched. A write whose two admins differ breaks the
register's contract, and the firmware may refuse all of it, losing the other
speeds' standards too. A port at 25G (or 50G) whose cap offers RS while its
partner's does not is `FEC FAILED: standard rs for … not set: 25g and 50g admin
must match, and the firmware offers no rs override for 50g (cap 0x3; 25g cap
0x7)`.

**What the driver does** (`eth::set_fec`, `layout::pplm`): before the port
trains, read PPLM; for every speed whose cap offers its standard (10G/40G
no FEC, 25G/50G/100G RS, PAM4 RS(544)), set that admin, keeping every other
bit (read-modify-write); write it with local_port; read it back. A refused
read, write or read-back is `FEC FAILED: … refused` (also `alarm!`, with the
trace). A speed whose cap does not offer its standard is left as it is
(auto), and so are both 25G and 50G when either does not offer RS. PPLM, like PTYS's admin fields (PRM 11.1.2 note), takes effect at
link training: if PAOS says the port was already administratively up and PPLM
changed, the driver writes PAOS admin down (2) and up (1), each with `ase`.
After the link wait, PPLM is read again for the line (`layout::fec_now`,
#22): the field of the speed the port **runs** (`eth_proto_oper`) when the
link is up, else of the fastest it can (`eth_proto_capability`). So a
40G-capable port running 25G is judged on the 25G field. Its admin must read
as the standard, else `FEC FAILED: … not set: 25g admin reads back 0x0, not
0x4` (or `the firmware offers no rs override for 25g (cap 0x1)`), with an
`alarm!`; when it does, the line carries `fec_mode_active` if the link is up. A mode other than the
standard is `FEC FAILED: standard rs for … set (PPLM 25g cap 0x7 admin 0x4),
but the link runs fc (fec_mode_active 0x2)`, raw values on the line so the
console alone says what the registers held.

**`fec_mode_active` is a bitmask, not the enum's index.** 09b0615 read it as
the index (2 = RS) and printed `FEC FAILED: … but the link runs other` on both
C2NR0Q2 ports (ConnectX-4 Lx, 25GBASE-SR, link up; install C2NR0Q2-1794677894).
"other" meant a value outside 0/1/2/3/7/9, and no other index is a 25G mode
(4–6, 8, 10+ are 544/272 PAM4 modes); bit 2 (0x4) is RS. So the decode
follows the adb's "(bitmask)", and the line now carries the raw value to
confirm it on the next run (HW-CHECK 5).

### 2.1 The fields above 100G (#9)

| Speed (lanes) | Cap | Admin | Standard |
|---|---|---|---|
| 50G ×1, 100G ×2, 200G ×4, 400G ×8 | 1Ch, 18h (table above) | 24h, 20h | RS(544,514), bit 7 |
| 100G ×1 / 200G ×2 | 2Ch 15:0 / 31:16 | 48h 15:0 / 31:16 | interleaved RS(544), bit 6 / bit 7 |
| 400G ×4 / 800G ×8 | 28h 15:0 / 31:16 | 44h 15:0 / 31:16 | bit 7 |
| 800G ×4 / 1.6T ×8 | 58h 15:0 / 31:16 | 60h 15:0 / 31:16 | RS(544) on the quad engine, bit 4 |
| 200G ×1 / 400G ×2 | 5Ch 15:0 / 31:16 | 64h 15:0 / 31:16 | bit 4 |

For the first row the adb's cap fields define bit 9 only (the low-latency
RS(272,257+1)), "all others are reserved", though the admin fields take bit 7.
So a cap without bit 7 does not mean the standard is missing: the admin stays
auto (`FecResult::Auto`), and the line fails only if the link runs something
else. `fec_mode_active` bits 4 and 6 (quad, interleaved) count as RS(544).

## 3. PDDR — Port Diagnostics Database, 0x5031, 0x100 bytes

`pddr_reg_ext`: local_port 00h 23:16, `page_select` 04h 7:0 (index; 3 = Module
Info page), `page_data` from 08h. `pddr_module_info_ext`, offsets within the page:

| Offset | Bits | Field |
|---|---|---|
| 04h | 31:28 | cable_type: 1 active, 2 optical, 3 passive copper, 4 unplugged, 5 twisted pair |
| 04h | 23:16 | cable_length (m; CMIS: multiplier in 7:6) |
| 04h | 15:8 | cable_identifier: 0 QSFP28, 1 QSFP+, 2 SFP28/SFP+, 3 QSA, 4 backplane, 5 SFP-DD, 6 QSFP-DD, 7 QSFP-CMIS, 8 OSFP |
| 14h | 16 B | vendor_name (ASCII, space padded) |
| 24h | 16 B | vendor_pn |

The standard FEC follows the PTYS media and speed, except on 100G over four
NRZ lanes, where `ext_ethernet_compliance_code` (00h 15:8) decides (section 5).

## 4. PTYS's extended protocols (#9)

`ptys_reg_ext`: `ext_eth_proto_capability` 08h, `ext_eth_proto_admin` 14h,
`ext_eth_proto_oper` 20h. Table 108 has no bit for a PAM4 speed; these do
(`layout::EXT_PROTOS`: bit 8 50G ×1, 10/11 100G ×2/×1, 12/13/14 200G ×4/×2/×1,
15/16/17 400G ×8/×4/×2, 19/20 800G ×8/×4, 23 1.6T ×8, and the older speeds
again). `layout::media` takes the Table 108 masks first and the extended ones
for a link they do not name or a faster capability, so a ConnectX-4 or 5 reads
as before. A bit names lanes, not the medium. The driver only reads them; the
firmware picks the speed. **HW-CHECK:** no card with PAM4 has run it.

## 5. The bits Table 108 leaves out, and 100GBASE-LR4/ER4 (#28)

`ptys_reg_ext`, `eth_proto_capability`: bit 23 100GBASE-LR4/ER4, 26 10GBASE-T,
25 1000BASE-T, 24 100BASE-TX, 10 10BASE-T, 9 SGMII at 100M. All are in
`layout::PROTOS`. A BASE-T PHY has its own coding, so those have no PPLM field:
nothing is set or judged, and the line says `fec none`.

100GBASE-LR4 and ER4 have no FEC (802.3ba), but take their FEC from the same
100G field as SR4/CR4/KR4, whose standard is RS (adb: bit 0 no FEC, bit 2 RS).
The admin must be right before the port trains, when PTYS gives only what the
port can run. So the module decides (`pddr::Module::optic_100g`): on a QSFP28
(`cable_identifier` 0) the adb lists `ext_ethernet_compliance_code` as

| Code | Medium | 100G admin |
|---|---|---|
| 3, 4 | 100GBASE-LR4, 100GBASE-ER4 | no FEC |
| 6, 7, 23 | 100G CWDM4, PSM4, CLR4 | RS; not IEEE media, so this is the driver's choice. PTYS may give them bit 23, so the code goes first |
| other | SR4, CR4, AOC, unspecified | by PTYS: RS, or no FEC if bit 23 is the only 100G medium |

On an SFP28 codes 3 and 4 are 25GBASE-LR/ER, which take RS as 25G does. A CMIS
module holds another table in that byte, so it goes by PTYS. An LR4 module
whose code is not one of these gets RS; if it links, the line says `FEC FAILED:
… 100g-lr4 admin reads back 0x4, not 0x1`. **HW-CHECK:** no card here has a
100G or BASE-T port, so none of this has run.

## The line

```
stormnic-mlx5 0.1.0: 0000:84:00.0 15b3:1015 ConnectX-4 Lx port 1: MAC …, 25GBASE-SR 25g, SFP28/SFP+ optical FS SFP-25GSR-85, fec rs (standard for 25GBASE-SR, running rs), link up, SNP installed, MTU 9000
```

## HW-CHECKs (first metal run)

1. Does the ConnectX-4 Lx firmware answer PPLM with 0x80 bytes (the adb's
   size), or refuse a length it does not know? (`PPLM read refused` on the line.)
2. The caps it shows for 10G/40G and 25G (traced `PPLM 25g: cap …`).
3. Does PDDR's module page answer on this firmware (`PCAM` bit 43
   `PDDR_register_is_supported`)? Otherwise the line has no module part.
4. After the PAOS down/up, does the link come back within the link wait?

First run (09b0615, C2NR0Q2, 2026-11-14): 1 yes (PPLM read, written and read
back with the 25G admin RS); 3 yes (`SFP28/SFP+ optical QSFPTEK QT-SFP28-SR`);
4 yes (link up on both ports). 2 is only in the trace, not captured.

5. `fec_mode_active` on a 25G RS link reads 0x4 (bitmask)? The line shows
   `running rs` if so; a `FEC FAILED … (fec_mode_active 0x…)` says otherwise.

Second run (32ddb3f, stormbootx 0.42.0 serial 12, 2026-11-14 20:30Z): 5 yes.
Every port with link ran RS on both cards: C2NR0Q2 02:00.0 and 02:00.1, forge1
84:00.1, each `fec rs (standard for 25GBASE-SR, running rs)`, switch untouched.
forge1 84:00.0 has RS set and no link (as under FlexBoot); its diagnosis is #13
(docs/spec/linkdiag.md).
