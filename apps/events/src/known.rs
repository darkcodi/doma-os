//! Lines that the kernel writes at nearly every start of many computers, as a warning or an error, although nothing is wrong
//! and nobody can do anything about them. Event Viewer calls them information. They are all there, and their properties say
//! what the kernel called them.
//!
//! A line belongs in here only if it says nothing about a fault that somebody could feel.

/// The line has one of these in it.
pub const HARMLESS: &[&str] = &[
    // Tables in the firmware of many laptops name parts that aren't built in.
    "ACPI BIOS Error (bug): Could not resolve symbol",
    "ACPI BIOS Error (bug): Failure creating named object",
    "ACPI Error: AE_NOT_FOUND",
    "ACPI Error: Aborting method",
    "ACPI BIOS Warning (bug)",
    "hpet_acpi_add: no address or irqs in _CRS",
    // How the processor is, and what the kernel does about it by itself.
    "ENERGY_PERF_BIAS: Set to 'normal', was 'performance'",
    "CPU bug present and SMT on, data leak possible",
    "x86/cpu: SGX disabled",
    // Parts that work all the same.
    "i8042: PNP: PS/2 appears to have AUX port disabled",
    "says it can support a different bus",
    "usb: port power management may be unreliable",
    "missing or invalid SUBNQN field",
    "Assuming drive cache: write through",
    // Files that only some computers have.
    "Direct firmware load for regulatory.db failed",
    // The kernel counts what it didn't write twice.
    "callbacks suppressed",
];
