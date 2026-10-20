ENTRY(_start)

PHDRS
{
    rodata PT_LOAD FLAGS(4);
    text PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
}

SECTIONS
{
    /* The admitted image arena already includes this slot. Constants are R/NX;
       text, writable data and the stack guard keep their existing ceilings. */
    . = 0x0000400000001000;
    .rodata : ALIGN(4K) {
        *(.rodata .rodata.*)
        *(.lrodata .lrodata.*)
    } :rodata
    ASSERT(SIZEOF(.rodata) <= 4K, "GenOS shell constants exceed one page")

    . = 0x0000400000002000;
    .data : ALIGN(4K) {
        *(.data.process)
        *(.data .data.*)
        *(.ldata .ldata.*)
        *(.got .got.*)
        *(.bss .bss.*)
        *(.lbss .lbss.*)
        *(COMMON)
    } :data
    ASSERT(SIZEOF(.data) <= 4K, "GenOS shell data exceeds one page")

    . = 0x0000400000003000;
    .text : ALIGN(4K) {
        *(.text._start)
        *(.text .text.*)
        *(.ltext .ltext.*)
    } :text
    ASSERT(SIZEOF(.text) <= 32K, "GenOS shell text exceeds eight pages")

    /DISCARD/ : {
        *(.eh_frame)
        *(.eh_frame_hdr)
        *(.note .note.*)
        *(.comment)
    }
}
