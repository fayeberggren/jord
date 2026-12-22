//! Compiles hot loops once per CPU vector width and picks one at run time.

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
            $crate::vectorised::return_if_supported! {
                ["avx512f", "avx512dq", "avx512bw", "avx512vl", "bmi1", "bmi2", "popcnt"]
                portable($($argument: $type),*) $(-> $result)?
            }
            $crate::vectorised::return_if_supported! {
                ["avx2", "bmi1", "bmi2", "popcnt"]
                portable($($argument: $type),*) $(-> $result)?
            }
            portable($($argument),*)
        }
    };
}
pub(crate) use vectorised;

/// Returns the result of an inlined function compiled for some features of x86-64 CPUs, if
/// this one has them all.
macro_rules! return_if_supported {
    (
        [$($feature:tt),*]
        $portable:ident($($argument:ident: $type:ty),*) $(-> $result:ty)?
    ) => {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature($(enable = $feature),*)]
            fn compiled($($argument: $type),*) $(-> $result)? {
                $portable($($argument),*)
            }
            if $(is_x86_feature_detected!($feature))&&* {
                // SAFETY: the CPU has every enabled feature.
                return unsafe { compiled($($argument),*) };
            }
        }
    };
}
pub(crate) use return_if_supported;
