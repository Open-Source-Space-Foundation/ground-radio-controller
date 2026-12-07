/* STM32U575VI: 2 MiB flash, 768 KiB SRAM (SRAM1, SRAM2 and SRAM3 are
   contiguous). */
MEMORY {
    FLASH : ORIGIN = 0x08000000, LENGTH = 2048K
    RAM   : ORIGIN = 0x20000000, LENGTH = 768K
}

/* The lowest address the stack may reach: the true start of RAM. flip-link
   moves ORIGIN(RAM) above the stack, so this is a literal, kept equal to the
   ORIGIN above. */
PROVIDE(__grc_ram_start = 0x20000000);
