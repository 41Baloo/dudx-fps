//! The shaders that the game compiles while it runs. Each is saved, so the game's thread compiles it
//! only once on a PC and gets it from us in every later session.

mod compiled_shader;
#[cfg(test)]
mod tests;

use compiled_shader::{CompiledShader, ShaderKey};
use hashbrown::HashMap;
use p101_hooks::{Decision, Feature, HookError, LoadedModule, Session, StopSignal, hook_site};
use std::{
    ffi::c_void,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    slice,
    sync::{
        OnceLock,
        mpsc::{self, Sender},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::S_OK,
        Graphics::Direct3D::{D3D_SHADER_MACRO, ID3DBlob},
    },
    core::{Error, HRESULT, IUnknown, PCSTR, h},
};

hook_site!(
    Compile(
        source: *const u8,
        length: u32,
        defines: *const D3D_SHADER_MACRO,
        include: *const c_void,
        entry_point: PCSTR,
        profile: PCSTR,
        flags: u32,
        code: *mut Option<ID3DBlob>,
        messages: *mut Option<ID3DBlob>,
        constants: *mut Option<IUnknown>,
    ) -> HRESULT,
    any before |source: *const u8, length, defines, include: *const c_void, entry_point, profile,
        flags, code: *mut Option<ID3DBlob>, messages: *mut Option<ID3DBlob>,
        constants: *mut Option<IUnknown>| {
        let lacks_output = code.is_null() || messages.is_null() || constants.is_null();
        let is_unusual = source.is_null() || !include.is_null() || lacks_output;
        let Some(cache) = CACHE.get().filter(|_| !is_unusual) else {
            return Decision::Forward(None);
        };
        let start = Instant::now();
        let source = unsafe { slice::from_raw_parts(source, length as usize) };
        let key = unsafe { cache.key(source, defines, [entry_point, profile], flags) };
        if unsafe { cache.write_outputs(key, code, messages, constants) }.is_some() {
            return Decision::Replace(S_OK);
        }
        Decision::Forward(Some(Compilation { key, start, code }))
    },
    after CompiledShaderCache::after,
);

static FEATURE: Feature = Feature::new("shader cache");
static CACHE: OnceLock<CompiledShaderCache> = OnceLock::new();

#[derive(Debug, thiserror::Error)]
pub enum ShaderCacheError {
    #[error("cannot load D3DX or its compiler: {0}")]
    Library(#[from] Error),
    #[error("cannot hook the compiler: {0}")]
    Hook(#[from] HookError),
    #[error("cannot start its thread: {0}")]
    Thread(io::Error),
    #[error("cannot read or write a file: {0}")]
    File(#[from] io::Error),
}

/// A call of the compiler that is still running.
#[derive(Clone, Copy)]
struct Compilation {
    key: ShaderKey,
    start: Instant,
    code: *mut Option<ID3DBlob>,
}

/// Answers the game's calls of the shader compiler with what it returned to the same call before.
pub struct CompiledShaderCache {
    /// Empty until our thread has read the files. The game compiles meanwhile.
    shaders: OnceLock<HashMap<ShaderKey, Vec<u8>>>,
    /// Has hashed the library of the compiler, on whose version the code depends.
    hasher: DefaultHasher,
    compiled: Sender<(CompiledShader, Duration)>,
    create_buffer: unsafe extern "system" fn(u32, *mut Option<ID3DBlob>) -> HRESULT,
    get_constant_table: unsafe extern "system" fn(*const c_void, *mut Option<IUnknown>) -> HRESULT,
}

impl CompiledShaderCache {
    const SAVE_INTERVAL: Duration = Duration::from_secs(1);

    /// Hooks the compiler and starts the thread that reads the folder and saves new shaders there.
    pub fn start(folder: PathBuf, session: &mut Session) -> Result<(), ShaderCacheError> {
        let d3dx = LoadedModule::load(h!("d3dx9_43.dll"))?;
        Compile::site().hook_import(unsafe { d3dx.function("D3DXCompileShader") }?, &FEATURE)?;
        let run = move |stop: &_| {
            if let Err(error) = Self::run(d3dx, &folder, stop) {
                tracing::warn!("shader cache stopped: {error}");
            }
        };
        let thread = session.spawn(FEATURE.name, run);
        thread.map(drop).map_err(ShaderCacheError::Thread)
    }

    fn run(d3dx: LoadedModule, folder: &Path, stop: &StopSignal) -> Result<(), ShaderCacheError> {
        let (sender, compiled) = mpsc::channel();
        let cache = Self::init(d3dx, sender)?;
        fs::create_dir_all(folder)?;
        cache.read(folder)?;
        while stop.sleep(Self::SAVE_INTERVAL) {
            let (mut count, mut time) = (0, Duration::ZERO);
            for (shader, compile_time) in compiled.try_iter() {
                shader.save(folder)?;
                count += 1;
                time += compile_time;
            }
            if count > 0 {
                tracing::info!("shader cache: the game compiled {count} shaders in {time:.1?}");
            }
        }
        Ok(())
    }

    /// Also keeps the compiler loaded, which D3DX would otherwise load anew for each shader.
    fn init(
        d3dx: LoadedModule,
        compiled: Sender<(CompiledShader, Duration)>,
    ) -> Result<&'static Self, ShaderCacheError> {
        let compiler = LoadedModule::load(h!("d3dcompiler_43.dll"))?;
        let mut hasher = DefaultHasher::new();
        fs::read(compiler.to_string())?.hash(&mut hasher);
        let cache = Self {
            shaders: OnceLock::new(),
            hasher,
            compiled,
            create_buffer: unsafe { d3dx.function("D3DXCreateBuffer") }?,
            get_constant_table: unsafe { d3dx.function("D3DXGetShaderConstantTable") }?,
        };
        Ok(CACHE.get_or_init(|| cache))
    }

    fn read(&self, folder: &Path) -> io::Result<()> {
        let files = fs::read_dir(folder)?.flatten();
        let shaders = files.filter_map(|file| CompiledShader::read(&file.path()));
        let codes = shaders.map(|shader| (shader.key, shader.code));
        let shaders = self.shaders.get_or_init(|| codes.collect());
        tracing::info!("shader cache: {} compiled shaders read", shaders.len());
        Ok(())
    }

    /// Returns the bytes in a buffer of D3DX, which is an `ID3DBlob` whose size has 32 bits.
    fn bytes(buffer: &ID3DBlob) -> Vec<u8> {
        let length = unsafe { buffer.GetBufferSize() } as u32;
        let start = unsafe { buffer.GetBufferPointer() }.cast();
        unsafe { slice::from_raw_parts(start, length as usize) }.to_vec()
    }

    /// # Safety
    /// The arguments must be those of a call of the compiler that has not returned.
    unsafe fn key(
        &self,
        source: &[u8],
        defines: *const D3D_SHADER_MACRO,
        names: [PCSTR; 2],
        flags: u32,
    ) -> ShaderKey {
        let defines = (0..).map_while(|index| unsafe { defines.add(index).as_ref() });
        let defines = defines.take_while(|define| !define.Name.is_null());
        let texts = defines.flat_map(|define| [define.Name, define.Definition]);
        let mut hasher = self.hasher.clone();
        (source, flags).hash(&mut hasher);
        for text in names.into_iter().chain(texts) {
            let bytes = (!text.is_null()).then(|| unsafe { text.as_bytes() });
            bytes.hash(&mut hasher);
        }
        ShaderKey(hasher.finish())
    }

    /// Writes what the compiler returned for this shader, or returns `None` if that is not known.
    ///
    /// # Safety
    /// The pointers must be those of a call of the compiler that has not returned.
    unsafe fn write_outputs(
        &self,
        key: ShaderKey,
        code: *mut Option<ID3DBlob>,
        messages: *mut Option<ID3DBlob>,
        constants: *mut Option<IUnknown>,
    ) -> Option<()> {
        let saved = self.shaders.get()?.get(&key)?;
        let mut buffer = None;
        unsafe {
            let _ = (self.create_buffer)(saved.len() as u32, &mut buffer);
            let start = buffer.as_ref()?.GetBufferPointer();
            start.copy_from_nonoverlapping(saved.as_ptr().cast(), saved.len());
            (self.get_constant_table)(start, constants).ok().ok()?;
            code.write(buffer);
            messages.write(None);
        }
        Some(())
    }

    fn after(compilation: Option<Compilation>, result: HRESULT) {
        if let (Some(cache), Some(Compilation { key, start, code })) = (CACHE.get(), compilation)
            && result.is_ok()
            && let Some(buffer) = unsafe { &*code }
        {
            let (code, time) = (Self::bytes(buffer), start.elapsed());
            let _ = cache.compiled.send((CompiledShader { key, code }, time));
        }
    }
}
