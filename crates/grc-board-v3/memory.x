/* STM32U575VI ACTIVE application slot (`512 KiB` starting at `0x0802_0000` in
   Bank 1). Must match `grc_bootloader::layout::STM32U5`. */
MEMORY {
    FLASH : ORIGIN = 0x08020000, LENGTH = 512K
    RAM   : ORIGIN = 0x20000000, LENGTH = 768K
}

/* The lowest address the stack may reach: the true start of RAM. flip-link
   moves ORIGIN(RAM) above the stack, so this is a literal, kept equal to the
   ORIGIN above. */
PROVIDE(__grc_ram_start = 0x20000000);
