//! The firmware version.

/// Defines `VERSION_STR`, the commit hash from the build system (§10), and the
/// same string in flash so a probe attached after boot can read it. The build
/// fails without `GRC_VERSION`.
#[macro_export]
macro_rules! version {
    () => {
        /// The firmware version.
        const VERSION_STR: &str = env!("GRC_VERSION");

        #[used]
        #[unsafe(no_mangle)]
        #[unsafe(link_section = ".rodata.grc_version")]
        static GRC_FIRMWARE_VERSION: [u8; VERSION_STR.len()] = {
            let mut bytes = [0; VERSION_STR.len()];
            let mut i = 0;
            while i < bytes.len() {
                bytes[i] = VERSION_STR.as_bytes()[i];
                i += 1;
            }
            bytes
        };
    };
}
