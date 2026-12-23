/* STM32U575VI bootloader partition (first 112 KiB of Bank 1).
   Must match `grc_bootloader::layout::STM32U5`. */
MEMORY {
    FLASH : ORIGIN = 0x08000000, LENGTH = 112K
    RAM   : ORIGIN = 0x20000000, LENGTH = 768K
}

PROVIDE(__grc_ram_start = 0x20000000);
