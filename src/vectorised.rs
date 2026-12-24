//! Compiles hot loops once per CPU vector width and picks one at run time.

#[cfg(target_arch = "x86_64")]
use std::sync::LazyLock;

/// What a loop is compiled for besides baseline x86-64.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub enum Registers {
    Avx2,
    Avx512,
}
/// The widest that this CPU has with every feature that [`vectorised`] enables for them. Found out
/// once, as loops ask each time they run.
#[cfg(target_arch = "x86_64")]
pub static WIDEST: LazyLock<Option<Registers>> = LazyLock::new(|| {
    macro_rules! has {
        ($($feature:tt)*) => { $(is_x86_feature_detected!($feature))&&* };
    }
    let has_avx2 = has!("avx2" "bmi1" "bmi2" "popcnt");
    let has_avx512 = has_avx2 && has!("avx512f" "avx512dq" "avx512bw" "avx512vl");
    match (has_avx512, has_avx2) {
        (true, _) => Some(Registers::Avx512),
        (_, true) => Some(Registers::Avx2),
        _ => None,
    }
});

/// Defines a function whose body is compiled for baseline x86-64, AVX2, and
/// AVX-512 registers. Rust never contracts multiply-add pairs, so every variant
/// returns identical bits.
macro_rules! vectorised {
    (
        $(#[$meta:meta])*
        $visibility:vis fn $name:ident($($argument:ident: $type:ty),* $(,)?) $(-> $result:ty)?
        $body:block
    ) => {
        $(#[$meta])*
        $visibility fn $name($($argument: $type),*) $(-> $result)? {
            #[inline(always)]
            fn portable($($argument: $type),*) $(-> $result)? $body
            #[cfg(target_arch = "x86_64")]
            {
                use $crate::vectorised::{Registers, WIDEST};
                #[target_feature(enable = "avx2,bmi1,bmi2,popcnt")]
                fn with_avx2($($argument: $type),*) $(-> $result)? {
                    portable($($argument),*)
                }
                #[target_feature(enable = "avx512f,avx512dq,avx512bw,avx512vl,bmi1,bmi2,popcnt")]
                fn with_avx512($($argument: $type),*) $(-> $result)? {
                    portable($($argument),*)
                }
                match *WIDEST {
                    // SAFETY: the CPU has every enabled feature.
                    Some(Registers::Avx512) => return unsafe { with_avx512($($argument),*) },
                    // SAFETY: as above.
                    Some(Registers::Avx2) => return unsafe { with_avx2($($argument),*) },
                    None => {}
                }
            }
            portable($($argument),*)
        }
    };
}
pub(crate) use vectorised;
