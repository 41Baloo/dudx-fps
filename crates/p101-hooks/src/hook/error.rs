use crate::{Address, FunctionAddress, MemoryError};

#[derive(Debug, thiserror::Error)]
pub enum HookError {
    #[error("the slot address {0} is null or not aligned")]
    InvalidSlot(Address),
    #[error(transparent)]
    Memory(#[from] MemoryError),
    #[error("cannot make the vtable slot at {slot} writable: {cause}")]
    ProtectFailed {
        slot: Address,
        cause: windows::core::Error,
    },
    #[error("the vtable slot at {slot} holds {found} instead of {expected}")]
    UnexpectedPointer {
        slot: Address,
        expected: Address,
        found: FunctionAddress,
    },
    #[error("a shutdown is already requested")]
    ShuttingDown,
    #[error("the vtable at {0} is in no library")]
    ForeignVtable(Address),
    #[error("slot {index} of the vtable holds {found} instead of the original method")]
    ForeignFunction {
        index: usize,
        found: FunctionAddress,
    },
    #[error("no room for the original function of the vtable slot at {0}")]
    TooManyOriginals(Address),
    #[error("the module does not import the function")]
    NotImported,
}
