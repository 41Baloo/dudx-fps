use super::{device_methods, forward::Forward};
use crate::SharedDevice;
use p101_hooks::{Address, FunctionAddress, GameMemory, HookError, SystemD3d9};
use std::{
    ffi::c_void,
    mem::offset_of,
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
};
use windows::{
    Win32::{
        Graphics::Direct3D9::{IDirect3DDevice9, IDirect3DDevice9_Vtbl},
        System::Threading::GetCurrentThreadId,
    },
    core::{IUnknown_Vtbl, Interface},
};

const METHOD_COUNT: usize = size_of::<IDirect3DDevice9_Vtbl>() / size_of::<usize>();

/// Direct3D's own methods, which are the same for all devices that have our vtable.
pub(super) static ORIGINAL: OnceLock<IDirect3DDevice9_Vtbl> = OnceLock::new();

/// The ID of the thread that has made the newest device with our vtable.
static OWNER_THREAD: AtomicU32 = AtomicU32::new(0);

/// The vtable of ours that the game's device gets and keeps for as long as it lives. Other programs may
/// hook it.
#[repr(C)]
pub struct DeviceVtable {
    methods: IDirect3DDevice9_Vtbl,
    /// Direct3D's own, which it calls through the device too.
    internal_methods: [usize; Self::INTERNAL_COUNT],
}

impl DeviceVtable {
    /// More slots than Direct3D has after its public methods.
    const INTERNAL_COUNT: usize = 256 - METHOD_COUNT;

    /// Gives the vtable to a new device of this thread. Fails if a method of the device is not
    /// Direct3D's own, or not the one that earlier devices had.
    pub fn install(device: &SharedDevice) -> Result<(), HookError> {
        let vtable: *const IDirect3DDevice9_Vtbl = Interface::vtable(&**device);
        let own = unsafe { vtable.read() };
        let methods = Self::addresses(&own).map(Address::new);
        let foreign = |index: usize| {
            let found = FunctionAddress(methods[index]);
            Err(HookError::ForeignFunction { index, found })
        };
        let direct3d = SystemD3d9::get().map(|system| system.module);
        let is_direct3d = |method| direct3d.is_some_and(|direct3d| direct3d.contains(method));
        if let Some(index) = methods.iter().position(|&method| !is_direct3d(method)) {
            return foreign(index);
        }
        let mut internal_methods = [0; Self::INTERNAL_COUNT];
        let after_methods = vtable.wrapping_add(1).cast();
        unsafe { GameMemory::assume_unchanged() }
            .read_slice(after_methods, &mut internal_methods)?;
        let kept = Self::addresses(ORIGINAL.get_or_init(|| own)).map(Address::new);
        if let Some(index) = (0..METHOD_COUNT).find(|&index| methods[index] != kept[index]) {
            return foreign(index);
        }
        let ours = Box::new(Self {
            methods: unsafe { ptr::read(&OUR_VTABLE) },
            internal_methods,
        });
        let device: *mut *const Self = device.as_raw().cast();
        unsafe { device.write(Box::into_raw(ours)) };
        OWNER_THREAD.store(unsafe { GetCurrentThreadId() }, SeqCst);
        Ok(())
    }

    /// Returns the device if it is the game's: this thread has made it, and it has a method of ours. An
    /// add-on may call our methods for a device of its own.
    ///
    /// # Safety
    /// The device must be null or live.
    pub unsafe fn game_device(device: &*mut c_void) -> Option<&IDirect3DDevice9> {
        if OWNER_THREAD.load(SeqCst) != unsafe { GetCurrentThreadId() } {
            return None;
        }
        let device = unsafe { IDirect3DDevice9::from_raw_borrowed(device) };
        device.filter(|device| Self::has_method_of_ours(device))
    }

    /// Returns whether a device has at least one method of ours. Other programs may have replaced some.
    pub fn has_method_of_ours(device: &IDirect3DDevice9) -> bool {
        let methods = Self::addresses(Interface::vtable(device));
        let mut pairs = methods.iter().zip(Self::addresses(&OUR_VTABLE));
        pairs.any(|(method, ours)| method == ours)
    }

    fn addresses(vtable: &IDirect3DDevice9_Vtbl) -> &[usize; METHOD_COUNT] {
        unsafe { &*ptr::from_ref(vtable).cast() }
    }

    /// Returns Direct3D's own methods.
    ///
    /// # Panics
    /// If no device has our vtable yet.
    pub fn original() -> &'static IDirect3DDevice9_Vtbl {
        #[cfg(feature = "testing")]
        if let Some(changed) = super::test_present::changed_vtable() {
            return changed;
        }
        let original = ORIGINAL.get();
        original.expect("Direct3D's methods are kept before ours can be called")
    }

    /// Returns Direct3D's own method in a slot.
    ///
    /// # Safety
    /// `F` must be the type of that method.
    pub unsafe fn original_at<const SLOT: usize, F: Copy>() -> F {
        const { assert!(SLOT < METHOD_COUNT && size_of::<F>() == size_of::<usize>()) }
        let methods: *const F = ptr::from_ref(Self::original()).cast();
        unsafe { methods.add(SLOT).read() }
    }
}

/// Lists every method with what becomes of a call of the game while a loop runs:
///
/// - `answer`: the function of that name in `device_methods` records it, answers it or ends the loop.
/// - `forward`: Direct3D answers it at once, whatever the draw thread still has to play.
/// - `stop_and_forward`: it depends on that, so the loop ends first.
///
/// Without a loop Direct3D answers them all.
macro_rules! device_vtable {
    (@slot $($name:ident).+) => {
        offset_of!(IDirect3DDevice9_Vtbl, $($name).+) / size_of::<usize>()
    };
    (@method answer $name:ident) => { device_methods::$name };
    (@method forward $($name:ident).+) => {
        Forward::<{ device_vtable!(@slot $($name).+) }, false>::METHOD
    };
    (@method stop_and_forward $name:ident) => {
        Forward::<{ device_vtable!(@slot $name) }, true>::METHOD
    };
    ($($mode:ident { $($name:ident)+ })+) => {
        static OUR_VTABLE: IDirect3DDevice9_Vtbl = IDirect3DDevice9_Vtbl {
            base__: IUnknown_Vtbl {
                QueryInterface: device_vtable!(@method forward base__.QueryInterface),
                AddRef: device_vtable!(@method forward base__.AddRef),
                Release: device_vtable!(@method forward base__.Release),
            },
            $($($name: device_vtable!(@method $mode $name),)+)+
        };

        /// By slot, for the log.
        pub const METHOD_NAMES: [&str; METHOD_COUNT] = {
            let mut method_names = ["IUnknown"; METHOD_COUNT];
            $($(method_names[device_vtable!(@slot $name)] = stringify!($name);)+)+
            method_names
        };
    };
}

device_vtable! {
    answer {
        TestCooperativeLevel Reset Present BeginScene EndScene Clear SetTransform SetViewport
        SetMaterial SetLight LightEnable SetRenderState SetTexture SetTextureStageState
        SetSamplerState DrawPrimitive DrawIndexedPrimitive SetVertexDeclaration SetFVF
        SetVertexShader SetVertexShaderConstantF SetStreamSource SetStreamSourceFreq SetIndices
        SetPixelShader SetPixelShaderConstantF CreateStateBlock CreateVertexDeclaration
        EndStateBlock SetScissorRect GetViewport
    }
    forward {
        GetAvailableTextureMem GetNumberOfSwapChains GetDirect3D GetDeviceCaps GetCreationParameters
        ShowCursor GetDisplayMode GetRasterStatus GetGammaRamp CreateVertexShader CreatePixelShader
        SetCursorProperties SetCursorPosition SetGammaRamp CreateVertexBuffer CreateIndexBuffer
        CreateOffscreenPlainSurface CreateCubeTexture CreateTexture CreateRenderTarget
        CreateDepthStencilSurface CreateVolumeTexture
    }
    stop_and_forward {
        EvictManagedResources BeginStateBlock GetSoftwareVertexProcessing GetNPatchMode
        SetDialogBoxMode GetDepthStencilSurface SetDepthStencilSurface GetMaterial
        SetClipStatus GetClipStatus ValidateDevice SetCurrentTexturePalette GetCurrentTexturePalette
        GetScissorRect SetSoftwareVertexProcessing SetNPatchMode GetFVF GetIndices DeletePatch
        CreateAdditionalSwapChain GetSwapChain UpdateTexture GetRenderTargetData GetFrontBufferData
        GetRenderTarget SetRenderTarget GetTransform MultiplyTransform GetLight GetLightEnable
        SetClipPlane GetClipPlane GetRenderState GetTexture SetPaletteEntries GetPaletteEntries
        GetStreamSourceFreq CreateQuery ColorFill GetTextureStageState GetSamplerState
        GetVertexShaderConstantF SetVertexShaderConstantI GetVertexShaderConstantI
        SetVertexShaderConstantB GetVertexShaderConstantB GetPixelShaderConstantF
        SetPixelShaderConstantI GetPixelShaderConstantI SetPixelShaderConstantB
        GetPixelShaderConstantB DrawRectPatch DrawTriPatch UpdateSurface GetStreamSource
        DrawPrimitiveUP StretchRect ProcessVertices DrawIndexedPrimitiveUP GetBackBuffer
        GetVertexDeclaration GetVertexShader GetPixelShader
    }
}
