//! The macros in which the modules of the layouts are written.

/// Declares the signatures of a module: `NAME = "48 8B";` with one pattern for both compilers, or
/// `NAME = [14.29] "48 8B" [14.20] "49 8B";` where their code differs. A label such as `TIMER:`
/// becomes a constant in the signature's module, for the instruction behind it.
macro_rules! signatures {
    (@marks $name:ident $($mark:ident)*) => {
        $(pub(crate) const $mark: $crate::code::Mark = $crate::code::Mark {
            signature: super::$name,
            label: concat!(" ", stringify!($mark), ":"),
        };)*
    };
    ($($name:ident =
        $($head:literal)? $($mark:ident: $part:literal)*
        $([14.29] $($new_head:literal)? $($new_mark:ident: $new_part:literal)*
        [14.20] $($old_head:literal)? $($old_mark:ident: $old_part:literal)*)?;
    )+) => {
        $(
            pub(crate) const $name: $crate::code::Signature = $crate::code::Signature {
                name: concat!(module_path!(), "::", stringify!($name)),
                msvc_14_29: concat!($($head,)? $(" ", stringify!($mark), ": ", $part,)* $(
                    $($new_head,)? $(" ", stringify!($new_mark), ": ", $new_part,)*
                )?),
                msvc_14_20: concat!($($head,)? $(" ", stringify!($mark), ": ", $part,)* $(
                    $($old_head,)? $(" ", stringify!($old_mark), ": ", $old_part,)*
                )?),
            };
            pastey::paste! {
                pub(crate) mod [<$name:lower>] {
                    $crate::layout::signatures!(@marks $name $($mark)* $($($new_mark)*)?);
                }
            }
        )+

        pub(crate) const SIGNATURES: &[$crate::code::Signature] = &[$($name),+];
    };
}
pub(crate) use signatures;

macro_rules! msvc {
    ($code:ident, [14.29] $new:expr, [14.20] $old:expr $(,)?) => {
        match $code.compiler {
            $crate::code::Compiler::Msvc14_29 => $new,
            $crate::code::Compiler::Msvc14_20 => $old,
        }
    };
}
pub(crate) use msvc;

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
