//! stormnic-mlx5: an `EFI_SIMPLE_NETWORK_PROTOCOL` driver for the mlx5
//! family (ConnectX-4 and later, BlueField), in Rust.
//!
//! The image is an EFI boot-service driver (see `build.rs`). Its entry point
//! installs `EFI_DRIVER_BINDING_PROTOCOL` on its own image handle and returns;
//! the firmware's `ConnectController` (stormbootx runs one after loading the
//! media's drivers) then offers it every controller. The binding is written
//! here rather than taken from uefi-rs, whose `Stop` refuses child handles.
//!
//! `Supported` takes a PCI physical function whose vendor/device is in
//! `DEVICES` and that no other driver holds. A platform's own driver always
//! wins: a NIC that already carries an SNP, or whose PCI I/O another driver
//! has opened `BY_DRIVER`, is left alone.
//!
//! `Start` brings the HCA up (`hca.rs`) and the Ethernet data path
//! (`eth.rs`), waits a few seconds for link, and installs an SNP with a MAC
//! device path on one child handle (`snp.rs`): each mlx5 port is its own PCI
//! function. `Stop` takes the child down, then the device (PRM 8.3). At
//! ExitBootServices the device is stopped without freeing anything, so no
//! DMA runs into memory the OS takes over.
//!
//! Everything about the hardware comes from the public ConnectX-4 PRM
//! (Rev 0.40), summarised with citations in `docs/spec/`.
#![no_main]
#![no_std]

extern crate alloc;

#[macro_use]
mod console;
mod cmd;
mod cmderr;
mod dma;
mod eth;
mod hca;
mod layout;
mod pci;
mod publish;
mod quiesce;
mod snp;
mod trace;
mod unwind;
mod wait;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::prelude::*;
use uefi::proto::network::snp::SimpleNetwork;
use uefi::{Handle, Identify};
use uefi_raw::protocol::device_path::DevicePathProtocol;
use uefi_raw::protocol::driver::DriverBindingProtocol;
use uefi_raw::table::boot::{BootServices, EventType, Tpl};
use uefi_raw::Event;

use pci::PciIo;

const VENDOR_MELLANOX: u16 = 0x15b3;

/// The devices this driver takes (physical functions; pci.ids), and what to
/// call them in the log. The PRM covers ConnectX-4 and 4 Lx. The later
/// families are the ones Linux's one mlx5 driver binds beside them (#9), so
/// they are taken to keep the interface; the trace says at Start that one has
/// not been run. Connect-IB (1011) has no Ethernet port and is left out.
/// stormbootx's `MLX5_TAKE_OVER` must name the same IDs (its
/// `build-nic-drivers.sh` reads them here, one to a line).
const DEVICES: &[(u16, &str)] = &[
    (0x1013, "ConnectX-4"),
    (0x1015, "ConnectX-4 Lx"),
    (0x1017, "ConnectX-5"),
    (0x1019, "ConnectX-5 Ex"),
    (0x101b, "ConnectX-6"),
    (0x101d, "ConnectX-6 Dx"),
    (0x101f, "ConnectX-6 Lx"),
    (0x1021, "ConnectX-7"),
    (0x1023, "ConnectX-8"),
    (0x1025, "ConnectX-9"),
    (0x1027, "ConnectX-10"),
    (0x2101, "ConnectX-10 NVLink-C2C"),
    (0xa2d2, "BlueField ConnectX-5"),
    (0xa2d6, "BlueField-2 ConnectX-6 Dx"),
    (0xa2dc, "BlueField-3 ConnectX-7"),
    (0xa2df, "BlueField-4"),
];
/// Devices this driver has been run on (docs/spec/metal.md): the ConnectX-4 Lx
/// on C2NR0Q2 and forge1, serial 14.
const TESTED: &[u16] = &[0x1015];

/// `EFI_OPEN_PROTOCOL_*` attributes, for the raw `OpenProtocol` calls.
const OPEN_GET_PROTOCOL: u32 = 0x02;
pub const OPEN_BY_CHILD_CONTROLLER: u32 = 0x08;
const OPEN_BY_DRIVER: u32 = 0x10;

/// How long `Start` waits for link before installing the SNP.
const LINK_WAIT_MS: u32 = 5_000;

fn model(vendor: u16, device: u16) -> Option<&'static str> {
    if vendor != VENDOR_MELLANOX {
        return None;
    }
    DEVICES.iter().find(|(d, _)| *d == device).map(|(_, n)| *n)
}

/// The boot services table, for the calls uefi-rs has no wrapper for.
pub fn bs() -> &'static BootServices {
    let st = uefi::table::system_table_raw().expect("system table");
    // SAFETY: the driver only runs while boot services exist (the
    // ExitBootServices notify function runs before they go).
    unsafe { &*(*st.as_ptr()).boot_services }
}

/// The TPL raised for a scope, restored when dropped.
pub struct TplGuard(Tpl);

impl TplGuard {
    pub fn raise(tpl: Tpl) -> TplGuard {
        // SAFETY: raising to TPL_CALLBACK is what every SNP driver does
        // around its hardware access.
        TplGuard(unsafe { (bs().raise_tpl)(tpl) })
    }
}

impl Drop for TplGuard {
    fn drop(&mut self) {
        unsafe { (bs().restore_tpl)(self.0) };
    }
}

/// Open the controller's PCI I/O. `GetProtocol` only looks; `ByDriver` claims
/// it, and fails with `ACCESS_DENIED` when another driver already has.
fn open_pci(
    agent: Handle,
    controller: Handle,
    attributes: OpenProtocolAttributes,
) -> uefi::Result<ScopedProtocol<PciIo>> {
    // SAFETY: the interface is only used for the duration of the callback,
    // and the firmware serialises driver-binding calls.
    unsafe {
        boot::open_protocol::<PciIo>(
            OpenProtocolParams { handle: controller, agent, controller: Some(controller) },
            attributes,
        )
    }
}

/// An mlx5 NIC on this controller: where it is and what it is. `None` for
/// anything else, which is every other handle in the system, so no logging.
fn identify(agent: Handle, controller: Handle) -> Option<(pci::Location, u16, &'static str)> {
    let mut pci = open_pci(agent, controller, OpenProtocolAttributes::GetProtocol).ok()?;
    let (vendor, device) = pci.ids().ok()?;
    let name = model(vendor, device)?;
    let loc = pci.location().ok()?;
    Some((loc, device, name))
}

/// A started controller: the device, its data path and its child.
pub struct Nic {
    controller: *mut c_void,
    pub pci: *mut PciIo,
    pub hca: hca::Hca,
    pub eth: eth::Eth,
    /// Boxed: each child's SNP address is what the firmware holds.
    #[allow(clippy::vec_box)]
    children: Vec<Box<snp::Child>>,
    ebs: Event,
    /// ExitBootServices has stopped the device.
    pub dead: bool,
}

/// The driver binding interface and the controllers it has started.
#[repr(C)]
struct Binding {
    proto: DriverBindingProtocol,
    nics: Vec<*mut Nic>,
}

/// # Safety
/// `this` is the interface `main` installed.
unsafe fn binding<'a>(this: *const DriverBindingProtocol) -> &'a mut Binding {
    unsafe { &mut *this.cast_mut().cast::<Binding>() }
}

unsafe extern "efiapi" fn supported(
    this: *const DriverBindingProtocol,
    controller: *mut c_void,
    _remaining: *const DevicePathProtocol,
) -> Status {
    let b = unsafe { binding(this) };
    let (Some(agent), Some(controller)) =
        (unsafe { Handle::from_ptr(b.proto.driver_binding_handle) }, unsafe { Handle::from_ptr(controller) })
    else {
        return Status::INVALID_PARAMETER;
    };
    let Some((loc, device, name)) = identify(agent, controller) else {
        return Status::UNSUPPORTED;
    };
    if b.nics.iter().any(|&n| unsafe { (*n).controller } == controller.as_ptr()) {
        return Status::ALREADY_STARTED;
    }
    let tag = || alloc::format!("stormnic-mlx5: {loc} {VENDOR_MELLANOX:04x}:{device:04x} {name}");

    let snp = OpenProtocolParams { handle: controller, agent, controller: None };
    if boot::test_protocol::<SimpleNetwork>(snp).unwrap_or(false) {
        say!("{}: already has an SNP, leaving it to the platform's driver", tag());
        return Status::UNSUPPORTED;
    }

    // Claim and immediately release: Supported must leave no trace.
    match open_pci(agent, controller, OpenProtocolAttributes::ByDriver) {
        Ok(_pci) => {
            trace!("{}: Supported", tag());
            Status::SUCCESS
        }
        Err(e) => {
            say!("{}: not taken, PCI I/O is held ({:?})", tag(), e.status());
            e.status()
        }
    }
}

unsafe extern "efiapi" fn start(
    this: *const DriverBindingProtocol,
    controller: *mut c_void,
    _remaining: *const DevicePathProtocol,
) -> Status {
    let b = unsafe { binding(this) };
    let agent = b.proto.driver_binding_handle;
    let bs = bs();
    let mut iface: *mut c_void = ptr::null_mut();
    let st = unsafe { (bs.open_protocol)(controller, &PciIo::GUID, &mut iface, agent, controller, OPEN_BY_DRIVER) };
    if st.is_error() {
        say!("stormnic-mlx5: Start: cannot claim PCI I/O ({st:?})");
        return st;
    }
    let close_pci = || {
        let _ = unsafe { (bs.close_protocol)(controller, &PciIo::GUID, agent, controller) };
    };
    let pci_ptr = iface.cast::<PciIo>();
    // SAFETY: opened BY_DRIVER above; it stays open until `stop`.
    let pci = unsafe { &mut *pci_ptr };
    let (Ok((vendor, device)), Ok(loc)) = (pci.ids(), pci.location()) else {
        close_pci();
        return Status::DEVICE_ERROR;
    };
    let name = model(vendor, device).unwrap_or("?");
    console::begin();
    let tag = alloc::format!("stormnic-mlx5: {loc} {vendor:04x}:{device:04x} {name}");
    trace!("{tag}:");
    trace!("  Start: bound; bringing up the HCA");
    if !TESTED.contains(&device) {
        trace!("  {name} ({device:04x}) has not been run with this driver yet");
    }

    let mut path: *mut c_void = ptr::null_mut();
    let st = unsafe {
        (bs.open_protocol)(controller, &DevicePathProtocol::GUID, &mut path, agent, controller, OPEN_GET_PROTOCOL)
    };
    if st.is_error() {
        alarm!("{tag}: Start: the controller has no device path ({st:?}); releasing the NIC");
        close_pci();
        return Status::UNSUPPORTED;
    }

    let Ok(mut hca) = hca::open(pci) else {
        alarm!("{tag}: Start: HCA bring-up failed, releasing the NIC");
        close_pci();
        return Status::DEVICE_ERROR;
    };
    let mut eth = match eth::open(&mut hca, pci) {
        Ok(eth) => eth,
        Err(_) => {
            alarm!("{tag}: Start: data path bring-up failed, releasing the NIC");
            hca::close(hca, pci);
            close_pci();
            return Status::DEVICE_ERROR;
        }
    };
    eth.wait_link(&mut hca, pci, LINK_WAIT_MS);
    eth.settle_mtu(&mut hca, pci);

    let nic = Box::into_raw(Box::new(Nic {
        controller,
        pci: pci_ptr,
        hca,
        eth,
        children: Vec::new(),
        ebs: ptr::null_mut(),
        dead: false,
    }));
    // SAFETY: `nic` is leaked until `stop` takes it back.
    let n = unsafe { &mut *nic };
    let release = |nic: *mut Nic| {
        let n = *unsafe { Box::from_raw(nic) };
        let pci = unsafe { &mut *n.pci };
        let mut hca = n.hca;
        eth::close(n.eth, &mut hca, pci);
        hca::close(hca, pci);
        close_pci();
    };
    // The ExitBootServices event before the child, so nothing that can fail
    // comes after the child is published (#19).
    let st = unsafe {
        (bs.create_event)(EventType::SIGNAL_EXIT_BOOT_SERVICES, Tpl::NOTIFY, Some(exit_boot_services), nic.cast(), &mut n.ebs)
    };
    if st.is_error() {
        // Without it the device would keep DMA running into the OS's memory.
        alarm!("{tag}: Start: ExitBootServices event: {st:?}; releasing the NIC");
        release(nic);
        return Status::DEVICE_ERROR;
    }
    // The default console output: one line per port (#8, as stormnic-mlx4#16):
    // driver, PCI location, MAC, media and speed (PTYS), module (PDDR), FEC
    // (PPLM) and link; and the card's own account of the link (#13). Read
    // before the child is published: these are firmware commands, and an SNP
    // user that the installation wakes sends its own (#34).
    let line = layout::Report {
        version: env!("CARGO_PKG_VERSION"),
        nic: &tag["stormnic-mlx5: ".len()..],
        port: n.eth.num(),
        mac: n.eth.mac(),
        modes: n.eth.modes(),
        up: n.eth.link_up(),
        module: n.eth.module(),
        fec: n.eth.fec(&mut n.hca, pci),
    };
    let line = alloc::format!("{line}, SNP installed, MTU {}", n.eth.mtu());
    let (up, num) = (n.eth.link_up(), n.eth.num());
    let diagnosis = n.eth.diagnosis(&mut n.hca, pci);
    match unsafe { snp::Child::install(nic, path.cast(), agent, controller) } {
        Ok(c) => n.children.push(c),
        Err((_, None)) => {
            alarm!("{tag}: Start: no SNP installed, releasing the NIC");
            let _ = unsafe { (bs.close_event)(n.ebs) };
            release(nic);
            return Status::DEVICE_ERROR;
        }
        Err((_, Some(c))) => {
            // A child the firmware still holds points at this NIC: keep both
            // (and PCI I/O BY_DRIVER), so a later Stop can withdraw them.
            alarm!("{tag}: Start: the half-published child is kept, and the NIC with it");
            n.children.push(c);
            b.nics.push(nic);
            return Status::DEVICE_ERROR;
        }
    }
    b.nics.push(nic);
    say!("{line}");
    // Under a port with no link, the card's own account of why (#13,
    // docs/spec/linkdiag.md); a linked port stays one line (the same lines
    // go to the trace, to compare with a port that is down).
    for l in diagnosis {
        note!(!up, "    port {num}: {l}");
    }
    Status::SUCCESS
}

unsafe extern "efiapi" fn stop(
    this: *const DriverBindingProtocol,
    controller: *mut c_void,
    children: usize,
    child_handles: *const *mut c_void,
) -> Status {
    let b = unsafe { binding(this) };
    let agent = b.proto.driver_binding_handle;
    let Some(at) = b.nics.iter().position(|&n| unsafe { (*n).controller } == controller) else {
        return Status::DEVICE_ERROR;
    };
    let nic = b.nics[at];
    let n = unsafe { &mut *nic };

    if children != 0 {
        // SAFETY: the firmware passes `children` handles.
        let handles = unsafe { core::slice::from_raw_parts(child_handles, children) };
        let mut ok = true;
        for &h in handles {
            if let Some(i) = n.children.iter().position(|c| c.handle == h) {
                if n.children[i].uninstall(agent, controller) {
                    n.children.remove(i);
                } else {
                    ok = false;
                }
            }
        }
        trace!("stormnic-mlx5: Stop: {} child handle(s) left", n.children.len());
        return if ok { Status::SUCCESS } else { Status::DEVICE_ERROR };
    }
    if !n.children.is_empty() {
        return Status::DEVICE_ERROR;
    }
    let bs = bs();
    let _ = unsafe { (bs.close_event)(n.ebs) };
    b.nics.remove(at);
    let n = *unsafe { Box::from_raw(nic) };
    trace!("stormnic-mlx5: Stop: tearing the device down");
    if !n.dead {
        let pci = unsafe { &mut *n.pci };
        let mut hca = n.hca;
        eth::close(n.eth, &mut hca, pci);
        hca::close(hca, pci);
    }
    let _ = unsafe { (bs.close_protocol)(controller, &PciIo::GUID, agent, controller) };
    Status::SUCCESS
}

/// ExitBootServices: stop the device's DMA in a bounded time (`quiesce.rs`).
/// No memory services, no console output, no timer services.
unsafe extern "efiapi" fn exit_boot_services(_event: Event, ctx: *mut c_void) {
    // SAFETY: the context is a started NIC, whose event `stop` closes first.
    let n = unsafe { &mut *ctx.cast::<Nic>() };
    if !n.dead {
        hca::quiesce(&mut n.hca, unsafe { &mut *n.pci });
        n.dead = true;
    }
}

#[entry]
fn main() -> Status {
    uefi::helpers::init().unwrap();
    console::init();
    let version = env!("CARGO_PKG_VERSION");
    let image = boot::image_handle().as_ptr();
    let b = Box::into_raw(Box::new(Binding {
        proto: DriverBindingProtocol {
            supported,
            start,
            stop,
            version: 0x10,
            image_handle: image,
            driver_binding_handle: image,
        },
        nics: Vec::new(),
    }));
    // SAFETY: the interface is leaked, so it lives as long as the image;
    // `build.rs` links the image as a boot-service driver, so its code stays.
    let r = unsafe {
        boot::install_protocol_interface(Some(boot::image_handle()), &DriverBindingProtocol::GUID, b.cast::<c_void>().cast_const())
    };
    match r {
        Ok(_) => {
            trace!("stormnic-mlx5 {version}: driver binding installed for {} device IDs", DEVICES.len());
            Status::SUCCESS
        }
        Err(e) => {
            say!("stormnic-mlx5 {version}: driver binding not installed: {:?}", e.status());
            e.status()
        }
    }
}
