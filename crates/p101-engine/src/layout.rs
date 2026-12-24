//! The two macros in which the modules of the layouts are written.

/// Declares the signatures of a module. A label such as `TIMER:` becomes a constant in the
/// signature's module, with the offset of the bytes that follow it.
macro_rules! signatures {
    (@marks $name:ident [$($before:literal),*]) => {};
    (@marks $name:ident [$($before:literal),*] $mark:ident: $part:literal $($rest:tt)*) => {
        pub(crate) const $mark: $crate::code::Mark =
            $crate::code::Mark::after(super::$name, concat!($($before, " ",)*));
        $crate::layout::signatures!(@marks $name [$($before,)* $part] $($rest)*);
    };
    ($($name:ident = $($head:literal)? $($mark:ident: $part:literal)*;)+) => {
        $(
            pub(crate) const $name: $crate::code::Signature = $crate::code::Signature {
                name: concat!(module_path!(), "::", stringify!($name)),
                bytes: concat!($($head,)? $(" ", $part,)*),
            };
            pastey::paste! {
                pub(crate) mod [<$name:lower>] {
                    $crate::layout::signatures!(@marks $name [$($head)?] $($mark: $part)*);
                }
            }
        )+

        pub(crate) const SIGNATURES: &[$crate::code::Signature] = &[$($name),+];
    };
}
pub(crate) use signatures;

/// Declares a layout: what we use of a class, each field with its place in the client. `find` runs
/// the lines from the top, the `let` lines first.
macro_rules! layout {
    (
        $(#[$meta:meta])*
        $name:ident($code:ident) {
            $(let $place:pat = $found:expr;)*
            $($(#[$field_meta:meta])* pub $field:ident: $type:ty = $value:expr,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug)]
        pub struct $name {
            $($(#[$field_meta])* pub $field: $type,)+
        }

        impl $name {
            pub(crate) fn find(
                $code: &$crate::code::Code<'_>,
            ) -> Result<Self, $crate::code::ResolveError> {
                $(let $place = $found;)*
                Ok(Self { $($field: $value,)+ })
            }
        }
    };
}
pub(crate) use layout;
