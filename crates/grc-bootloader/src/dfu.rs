//! USB DFU mode runner shared by the chip bootloader binaries.

use crate::{DFU_MANUFACTURER, DFU_PID, DFU_PRODUCT, DFU_VID};
use defmt::{info, warn};
use embassy_boot::BlockingFirmwareUpdater;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer};
use embassy_usb::class::dfu::consts::{DfuAttributes, Status};
use embassy_usb::class::dfu::dfu_mode::{self, DfuState, Handler};
use embassy_usb::driver::Driver;
use embassy_usb::{Builder, Config};
use embassy_usb_dfu::Reset;
use embassy_usb_dfu::dfu::FirmwareHandler;
use embedded_storage::nor_flash::NorFlash;
use static_cell::StaticCell;

/// USB DFU transfer block size. Multiple of both RP2350's 256-byte flash page
/// and STM32U5's 16-byte quad-word write size.
pub const DFU_BLOCK_SIZE: usize = 1024;

/// Length of the appended Ed25519 signature expected by `embassy-usb-dfu`.
const SIGNATURE_LEN: usize = 64;

/// Signals whenever the host starts or sends a DFU download block so the idle
/// timer resets during an active transfer.
static DFU_ACTIVITY: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Signals when a signed DFU image has passed verification and been marked for
/// swap, so `run_dfu` resets automatically even if the host omits `dfu-util -R`.
static DFU_COMPLETE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Wraps `embassy-usb-dfu`'s [`FirmwareHandler`] to signal download activity
/// and reject undersized transfers before `FirmwareHandler::finish` subtracts
/// the signature length.
pub struct GuardedHandler<'d, DFU: NorFlash, STATE: NorFlash, RST: Reset> {
    inner: FirmwareHandler<'d, DFU, STATE, RST, DFU_BLOCK_SIZE>,
    received: usize,
}

impl<'d, DFU: NorFlash, STATE: NorFlash, RST: Reset> GuardedHandler<'d, DFU, STATE, RST> {
    fn new(
        updater: BlockingFirmwareUpdater<'d, DFU, STATE>,
        reset: RST,
        public_key: &'static [u8; 32],
    ) -> Self {
        Self {
            inner: FirmwareHandler::new(updater, reset, public_key),
            received: 0,
        }
    }
}

impl<DFU: NorFlash, STATE: NorFlash, RST: Reset> Handler for GuardedHandler<'_, DFU, STATE, RST> {
    fn start(&mut self) -> Result<(), Status> {
        DFU_ACTIVITY.signal(());
        self.received = 0;
        self.inner.start()
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Status> {
        DFU_ACTIVITY.signal(());
        self.inner.write(data)?;
        self.received = self.received.saturating_add(data.len());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Status> {
        DFU_ACTIVITY.signal(());
        if self.received <= SIGNATURE_LEN {
            warn!("dfu image too short ({} bytes)", self.received);
            return Err(Status::ErrVerify);
        }
        let res = self.inner.finish();
        if res.is_ok() {
            DFU_COMPLETE.signal(());
        }
        res
    }

    fn system_reset(&mut self) {
        self.inner.system_reset();
    }
}

/// Type alias for the static DFU state owned by a chip bootloader binary.
pub type GuardedDfuState<DFU, STATE, RST> = DfuState<GuardedHandler<'static, DFU, STATE, RST>>;

/// Builds the DFU state for [`run_dfu`]. Store it in a `StaticCell` in the
/// chip bootloader so it has `'static` lifetime for `embassy-usb`.
pub fn new_state<DFU: NorFlash, STATE: NorFlash, RST: Reset>(
    updater: BlockingFirmwareUpdater<'static, DFU, STATE>,
    reset: RST,
    public_key: &'static [u8; 32],
) -> GuardedDfuState<DFU, STATE, RST> {
    DfuState::new(
        GuardedHandler::new(updater, reset, public_key),
        DfuAttributes::CAN_DOWNLOAD | DfuAttributes::MANIFESTATION_TOLERANT,
    )
}

/// Runs USB DFU mode until a signed firmware image finishes manifesting or
/// `idle_timeout` elapses with no download activity, then resets via `reset`.
///
/// Pass `idle_timeout: None` when the active slot has no valid application so
/// a blank stick waits indefinitely for its first image.
pub async fn run_dfu<D, DFU, STATE, RST>(
    driver: D,
    serial: &'static str,
    dfu_state: &'static mut GuardedDfuState<DFU, STATE, RST>,
    reset: RST,
    idle_timeout: Option<Duration>,
) -> !
where
    D: Driver<'static>,
    DFU: NorFlash + 'static,
    STATE: NorFlash + 'static,
    RST: Reset + Copy + 'static,
{
    static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; DFU_BLOCK_SIZE]> = StaticCell::new();

    let mut config = Config::new(DFU_VID, DFU_PID);
    config.manufacturer = Some(DFU_MANUFACTURER);
    config.product = Some(DFU_PRODUCT);
    config.serial_number = Some(serial);
    config.max_power = 100;
    config.max_packet_size_0 = 64;

    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESC.init([0; 256]),
        BOS_DESC.init([0; 256]),
        &mut [],
        CONTROL_BUF.init([0; DFU_BLOCK_SIZE]),
    );

    dfu_mode::usb_dfu(&mut builder, dfu_state, DFU_BLOCK_SIZE, |_| {});
    let mut usb = builder.build();

    DFU_ACTIVITY.reset();
    DFU_COMPLETE.reset();
    info!("dfu mode ready serial={}", serial);
    let reset_guard = async {
        let idle = async {
            match idle_timeout {
                Some(timeout) => loop {
                    match select(Timer::after(timeout), DFU_ACTIVITY.wait()).await {
                        Either::First(()) => {
                            warn!("dfu idle timeout; rebooting to active firmware");
                            return;
                        }
                        Either::Second(()) => {}
                    }
                },
                None => core::future::pending::<()>().await,
            }
        };
        let manifest_done = async {
            DFU_COMPLETE.wait().await;
            // Allow the host to read the final GETSTATUS (and issue USB reset if `-R` was used).
            Timer::after(Duration::from_millis(500)).await;
            info!("dfu manifest complete; rebooting to swap firmware");
        };
        match select(idle, manifest_done).await {
            Either::First(()) | Either::Second(()) => {}
        }
    };

    match select(usb.run(), reset_guard).await {
        Either::First(never) => match never {},
        Either::Second(()) => {}
    }
    reset.sys_reset();
    loop {
        core::hint::spin_loop();
    }
}
