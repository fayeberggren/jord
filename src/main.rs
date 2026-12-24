fn main() {
    if let Err(error) = jord::app::run() {
        eprintln!("Jord: {error}");
        std::process::exit(1);
    }
}

/// Takes the place of the function with which the standard library lists the functions that led to a
/// panic, and finds none. All code that reads their names from the binary is left out then, 0,21
/// megabytes. A release binary has no such names, and the place of a panic is printed anyway.
#[cfg(not(debug_assertions))]
#[unsafe(no_mangle)]
extern "C" fn _Unwind_Backtrace(_: *const (), _: *mut ()) -> i32 {
    const END_OF_STACK: i32 = 5;
    END_OF_STACK
}
// Libraries in the same process keep the real one.
#[cfg(not(debug_assertions))]
core::arch::global_asm!(".hidden _Unwind_Backtrace");
