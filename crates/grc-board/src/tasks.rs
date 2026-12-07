//! The task wrappers. Embassy tasks cannot be generic, so each board fixes its
//! USB driver type once and gets the five tasks that call the shared functions.

/// Defines the tasks `usb`, `control_receive`, `control_transmit`,
/// `data_receive` and `data_transmit` for the USB driver type `$driver`, and
/// `start_usb`, which builds the two ports and spawns all five.
#[macro_export]
macro_rules! board_tasks {
    ($driver:ty) => {
        #[embassy_executor::task]
        pub(crate) async fn usb(mut device: $crate::embassy_usb::UsbDevice<'static, $driver>) -> ! {
            device.run().await
        }

        #[embassy_executor::task]
        pub(crate) async fn control_receive(
            port: $crate::embassy_usb::class::cdc_acm::Receiver<'static, $driver>,
            bus: &'static $crate::bus::Bus,
            board: $crate::board::Board,
        ) -> ! {
            $crate::control_port::receive(port, bus, board).await
        }

        #[embassy_executor::task]
        pub(crate) async fn control_transmit(
            port: $crate::embassy_usb::class::cdc_acm::Sender<'static, $driver>,
            bus: &'static $crate::bus::Bus,
            board: $crate::board::Board,
        ) -> ! {
            $crate::control_port::transmit(port, bus, board).await
        }

        #[embassy_executor::task]
        pub(crate) async fn data_receive(
            port: $crate::embassy_usb::class::cdc_acm::Receiver<'static, $driver>,
            bus: &'static $crate::bus::Bus,
        ) -> ! {
            $crate::data_port::receive(port, bus).await
        }

        #[embassy_executor::task]
        pub(crate) async fn data_transmit(
            port: $crate::embassy_usb::class::cdc_acm::Sender<'static, $driver>,
            bus: &'static $crate::bus::Bus,
        ) -> ! {
            $crate::data_port::transmit(port, bus).await
        }

        /// Builds the USB device and its two ports and spawns their tasks, so
        /// the control port answers (and BOOTSEL works) before the radio
        /// starts.
        pub(crate) fn start_usb(
            spawner: &embassy_executor::Spawner,
            driver: $driver,
            serial: &'static str,
            bus: &'static $crate::bus::Bus,
            board: $crate::board::Board,
        ) {
            let (device, control, data) = $crate::usb::build(driver, serial);
            let (control_tx, control_rx) = control.split();
            let (data_tx, data_rx) = data.split();
            spawner.spawn($crate::defmt::unwrap!(usb(device)));
            spawner.spawn($crate::defmt::unwrap!(control_receive(
                control_rx, bus, board
            )));
            spawner.spawn($crate::defmt::unwrap!(control_transmit(
                control_tx, bus, board
            )));
            spawner.spawn($crate::defmt::unwrap!(data_receive(data_rx, bus)));
            spawner.spawn($crate::defmt::unwrap!(data_transmit(data_tx, bus)));
        }
    };
}
