//! Loads sidebar plugins into a sandbox and asks them for a sidebar description.
//!
//! Supports two ABIs:
//! - ABI v2 (preferred, zero-dealloc): exports `memory`, `input_buf(len) -> ptr`, and
//!   `render_v2(len) -> u64` returning `(out_ptr << 32) | out_len` pointing into guest-owned
//!   scratch buffers.
//! - ABI v1 (legacy compatibility, see docs/plugin-system/spec.md): exports `memory`,
//!   `alloc(len) -> ptr`, `dealloc(ptr, cap)` and `render(ptr, len) -> ptr`; the reply at
//!   the returned pointer is a 4-byte little-endian length followed by JSON.
use serde::de::DeserializeOwned;
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::Duration;
use wasmtime::error::{Context, Result, bail, format_err};
use wasmtime::{Config, Instance, Memory, Store, TypedFunc};

/// How long one call may run before it is interrupted, in epoch ticks of `TICK`.
pub const TICK: Duration = Duration::from_millis(10);
const DEADLINE_TICKS: u64 = 5;
/// Linear memory a plugin may grow to.
const MEMORY_LIMIT: usize = 16 << 20;
/// Maximum indirect-call table elements a plugin may allocate.
const TABLE_ELEMENTS_LIMIT: usize = 10_000;
/// Maximum `.wasm` module size accepted for compilation.
pub const MAX_WASM_BYTES: usize = 4 << 20;
/// The largest reply taken. A left column is rows of short text: past this it is a plugin
/// misbehaving, and reading it would happen outside the call's deadline.
pub const REPLY_LIMIT: usize = 1 << 20;

pub fn engine() -> Result<Engine> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    Engine::new(&config)
}

pub use wasmtime::{Engine, Module};

/// Compiles a module from its `.wasm` bytes for `Plugin::new`.
pub fn module(engine: &Engine, wasm: &[u8]) -> Result<Module> {
    if wasm.len() > MAX_WASM_BYTES {
        bail!(
            "wasm module too large ({} bytes, limit {MAX_WASM_BYTES})",
            wasm.len()
        );
    }
    Module::new(engine, wasm)
}

/// Compiles once; the bytes can be cached on disk and loaded with `Plugin::from_precompiled`.
pub fn precompile(engine: &Engine, wasm: &[u8]) -> Result<Vec<u8>> {
    if wasm.len() > MAX_WASM_BYTES {
        bail!(
            "wasm module too large ({} bytes, limit {MAX_WASM_BYTES})",
            wasm.len()
        );
    }
    engine.precompile_module(wasm)
}

struct WatchdogState {
    active: usize,
    stop: bool,
    ticks: u64,
}

struct WatchdogInner {
    state: Mutex<WatchdogState>,
    cv: Condvar,
}

/// On-demand epoch ticker for one `Engine`: sleeps indefinitely on a `Condvar` at 0 Hz
/// when no guest call is running, ticks at `TICK` while calls are active, and exits on `Drop`.
struct Watchdog {
    inner: Arc<WatchdogInner>,
    handle: Option<JoinHandle<()>>,
}

struct ActiveCall<'a>(&'a WatchdogInner);

impl Drop for ActiveCall<'_> {
    fn drop(&mut self) {
        let mut st = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active = st.active.saturating_sub(1);
    }
}

impl Watchdog {
    fn new(engine: Engine) -> Result<Self> {
        let inner = Arc::new(WatchdogInner {
            state: Mutex::new(WatchdogState {
                active: 0,
                stop: false,
                ticks: 0,
            }),
            cv: Condvar::new(),
        });
        let worker = Arc::clone(&inner);
        let handle = std::thread::Builder::new()
            .name("fibo-wasm-watchdog".into())
            .spawn(move || {
                let mut st = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    while st.active == 0 && !st.stop {
                        st = worker.cv.wait(st).unwrap_or_else(|e| e.into_inner());
                    }
                    if st.stop {
                        return;
                    }
                    let (next, _) = worker
                        .cv
                        .wait_timeout(st, TICK)
                        .unwrap_or_else(|e| e.into_inner());
                    st = next;
                    if st.stop {
                        return;
                    }
                    if st.active > 0 {
                        engine.increment_epoch();
                        st.ticks = st.ticks.saturating_add(1);
                    }
                }
            })
            .context("failed to spawn wasm watchdog thread")?;
        Ok(Self {
            inner,
            handle: Some(handle),
        })
    }

    fn arm(&self) -> ActiveCall<'_> {
        let mut st = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active += 1;
        if st.active == 1 {
            self.inner.cv.notify_one();
        }
        ActiveCall(&self.inner)
    }

    #[cfg(test)]
    fn ticks(&self) -> u64 {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ticks
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        {
            let mut st = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            st.stop = true;
            self.inner.cv.notify_all();
        }
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
        registry()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(_, entry)| entry.strong_count() > 0);
    }
}

type WatchdogRegistry = Mutex<Vec<(wasmtime::EngineWeak, Weak<Watchdog>)>>;

fn registry() -> &'static WatchdogRegistry {
    static REGISTRY: OnceLock<WatchdogRegistry> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

fn watchdog_for(engine: &Engine) -> Result<Arc<Watchdog>> {
    let mut list = registry().lock().unwrap_or_else(|e| e.into_inner());
    // Compare engines first. Dropping an unrelated watchdog's last Arc here
    // would re-enter the registry lock from Watchdog::drop.
    for (key, entry) in list.iter() {
        if key
            .upgrade()
            .is_some_and(|other| Engine::same(&other, engine))
            && let Some(found) = entry.upgrade()
        {
            return Ok(found);
        }
    }
    let created = Arc::new(Watchdog::new(engine.clone())?);
    list.push((engine.weak(), Arc::downgrade(&created)));
    Ok(created)
}

struct Limits(wasmtime::StoreLimits);

enum Abi {
    V2 {
        input_buf: TypedFunc<u32, u32>,
        render_v2: TypedFunc<u32, u64>,
    },
    V1 {
        alloc: TypedFunc<u32, u32>,
        dealloc: TypedFunc<(u32, u32), ()>,
        render: TypedFunc<(u32, u32), u32>,
    },
}

pub struct Plugin {
    store: Store<Limits>,
    memory: Memory,
    abi: Abi,
    instance: Instance,
    watchdog: Arc<Watchdog>,
    poisoned: bool,
}

impl Plugin {
    pub fn new(engine: &Engine, module: &Module) -> Result<Self> {
        let limits = wasmtime::StoreLimitsBuilder::new()
            .memory_size(MEMORY_LIMIT)
            .table_elements(TABLE_ELEMENTS_LIMIT)
            .tables(4)
            .memories(1)
            .instances(1)
            .build();
        let mut store = Store::new(engine, Limits(limits));
        store.limiter(|l| &mut l.0);
        store.set_epoch_deadline(DEADLINE_TICKS);
        let watchdog = watchdog_for(engine)?;
        let instance = {
            let _arm = watchdog.arm();
            // No imports: the plugin has no way to reach files, network or processes.
            Instance::new(&mut store, module, &[])?
        };
        let memory = instance
            .get_memory(&mut store, "memory")
            .context("plugin exports no memory")?;
        let abi = if let (Ok(input_buf), Ok(render_v2)) = (
            instance.get_typed_func::<u32, u32>(&mut store, "input_buf"),
            instance.get_typed_func::<u32, u64>(&mut store, "render_v2"),
        ) {
            Abi::V2 {
                input_buf,
                render_v2,
            }
        } else {
            Abi::V1 {
                alloc: instance.get_typed_func(&mut store, "alloc")?,
                dealloc: instance.get_typed_func(&mut store, "dealloc")?,
                render: instance.get_typed_func(&mut store, "render")?,
            }
        };
        Ok(Self {
            store,
            memory,
            abi,
            instance,
            watchdog,
            poisoned: false,
        })
    }

    /// # Safety
    /// `bytes` must come from `precompile` with the same engine configuration.
    pub unsafe fn from_precompiled(engine: &Engine, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_WASM_BYTES {
            bail!(
                "precompiled wasm module too large ({} bytes, limit {MAX_WASM_BYTES})",
                bytes.len()
            );
        }
        // SAFETY: forwarded to the caller.
        let module = unsafe { Module::deserialize(engine, bytes)? };
        Self::new(engine, &module)
    }

    /// Whether an earlier call trapped or violated the ABI; callers must drop and recreate.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    fn render_raw(&mut self, state: &[u8]) -> Result<Vec<u8>> {
        if self.poisoned {
            bail!("plugin instance is poisoned after an earlier error");
        }
        let result = (|| -> Result<Vec<u8>> {
            self.store.set_epoch_deadline(DEADLINE_TICKS);
            let len = u32::try_from(state.len()).context("state too large")?;
            let _arm = self.watchdog.arm();
            match &self.abi {
                Abi::V2 {
                    input_buf,
                    render_v2,
                } => {
                    let input = input_buf.call(&mut self.store, len)?;
                    self.memory.write(&mut self.store, input as usize, state)?;
                    let packed = render_v2.call(&mut self.store, len)?;
                    let out_ptr = (packed >> 32) as u32;
                    let out_len = (packed & 0xffff_ffff) as u32 as usize;
                    if out_len > REPLY_LIMIT {
                        bail!("回复太大（{out_len} 字节，最多 {REPLY_LIMIT}）");
                    }
                    let end = (out_ptr as usize)
                        .checked_add(out_len)
                        .context("reply pointer overflow")?;
                    let mem_size = self.memory.data_size(&self.store);
                    if end > mem_size {
                        bail!("reply out of bounds ({out_ptr}..{end}, memory size {mem_size})");
                    }
                    let mut reply = vec![0u8; out_len];
                    self.memory
                        .read(&mut self.store, out_ptr as usize, &mut reply)?;
                    Ok(reply)
                }
                Abi::V1 {
                    alloc,
                    dealloc,
                    render,
                } => {
                    let input = alloc.call(&mut self.store, len)?;
                    self.memory.write(&mut self.store, input as usize, state)?;
                    let out = render.call(&mut self.store, (input, len))?;
                    dealloc.call(&mut self.store, (input, len))?;
                    let mut header = [0u8; 4];
                    self.memory
                        .read(&mut self.store, out as usize, &mut header)?;
                    let n = u32::from_le_bytes(header) as usize;
                    if n > REPLY_LIMIT {
                        bail!("回复太大（{n} 字节，最多 {REPLY_LIMIT}）");
                    }
                    let total = n.checked_add(4).context("reply length overflow")?;
                    let payload_start = (out as usize)
                        .checked_add(4)
                        .context("reply pointer overflow")?;
                    let end = payload_start
                        .checked_add(n)
                        .context("reply pointer overflow")?;
                    let mem_size = self.memory.data_size(&self.store);
                    if end > mem_size {
                        bail!(
                            "reply out of bounds ({payload_start}..{end}, memory size {mem_size})"
                        );
                    }
                    let mut reply = vec![0u8; n];
                    self.memory
                        .read(&mut self.store, payload_start, &mut reply)?;
                    let total_u32 = u32::try_from(total).context("reply length overflow")?;
                    dealloc.call(&mut self.store, (out, total_u32))?;
                    Ok(reply)
                }
            }
        })();
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    /// One sidebar update: state JSON in, typed reply out in a single JSON parse.
    pub fn render_json<T: DeserializeOwned>(&mut self, state: &[u8]) -> Result<T> {
        let reply = self.render_raw(state)?;
        serde_json::from_slice(&reply)
            .map_err(|e| format_err!("plugin replied with invalid JSON: {e}"))
    }

    /// One sidebar update: state JSON in, sidebar JSON out. Any trap, timeout or bad
    /// reply is an error, never a crash; the caller falls back to the built-in view.
    pub fn render(&mut self, state: &[u8]) -> Result<Vec<u8>> {
        let reply = self.render_raw(state)?;
        serde_json::from_slice::<serde_json::Value>(&reply)
            .map_err(|e| format_err!("plugin replied with invalid JSON: {e}"))?;
        Ok(reply)
    }

    /// Calls a no-argument export; used to check that a runaway plugin is interrupted.
    pub fn call_raw(&mut self, name: &str) -> Result<u32> {
        if self.poisoned {
            bail!("plugin instance is poisoned after an earlier error");
        }
        self.store.set_epoch_deadline(DEADLINE_TICKS);
        let _arm = self.watchdog.arm();
        let f: TypedFunc<(), u32> = self.instance.get_typed_func(&mut self.store, name)?;
        let res = f.call(&mut self.store, ());
        if res.is_err() {
            self.poisoned = true;
        }
        res
    }
}

/// Kept for backwards compatibility with callers that previously spawned a 100 Hz global
/// ticker. Epoch advancement is now driven on demand by each `Plugin`'s `Watchdog` so
/// idle windows spend 0 Hz waking up.
pub fn start_ticker(_engine: &Engine) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A v1 module whose `render` returns a pointer to a reply it claims is `claimed` bytes.
    fn module_text(claimed: u32, body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
              (memory (export "memory") 2)
              (global $calls (mut i32) (i32.const 0))
              (func (export "alloc") (param i32) (result i32) (i32.const 1024))
              (func (export "dealloc") (param i32 i32))
              (data (i32.const 2048) "{{}}")
              (func (export "render") (param i32 i32) (result i32)
                (global.set $calls (i32.add (global.get $calls) (i32.const 1)))
                {body}
                (i32.store (i32.const 2044) (i32.const {claimed}))
                (i32.const 2044)))"#
        ))
        .unwrap()
    }

    fn plugin(engine: &Engine, wasm: &[u8]) -> Plugin {
        Plugin::new(engine, &module(engine, wasm).unwrap()).unwrap()
    }

    #[test]
    fn a_reply_claiming_too_much_is_refused_before_it_is_read() {
        let engine = engine().unwrap();
        let mut ok = plugin(&engine, &module_text(2, ""));
        assert_eq!(ok.render(b"{}").unwrap(), b"{}");
        let mut big = plugin(&engine, &module_text(REPLY_LIMIT as u32 + 1, ""));
        assert!(big.render(b"{}").unwrap_err().to_string().contains("太大"));
        assert!(big.is_poisoned());
        assert!(big.render(b"{}").is_err());
    }

    /// A runaway call is interrupted; the module itself is still good for a new instance.
    #[test]
    fn a_runaway_call_is_stopped_and_a_new_instance_answers() {
        let engine = engine().unwrap();
        start_ticker(&engine);
        let wasm = module_text(
            2,
            "(if (i32.eq (local.get 1) (i32.const 1)) (then (loop $l (br $l))))",
        );
        let compiled = module(&engine, &wasm).unwrap();
        let mut first = Plugin::new(&engine, &compiled).unwrap();
        let at = std::time::Instant::now();
        assert!(first.render(b"x").is_err());
        assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
        assert!(first.is_poisoned());
        assert!(
            first.render(b"{}").is_err(),
            "poisoned instance must refuse reuse"
        );
        let mut second = Plugin::new(&engine, &compiled).unwrap();
        assert_eq!(second.render(b"{}").unwrap(), b"{}");
    }

    #[test]
    fn idle_watchdog_performs_zero_epoch_ticks() {
        let engine = engine().unwrap();
        let p = plugin(&engine, &module_text(2, ""));
        let ticks_before = p.watchdog.ticks();
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(
            p.watchdog.ticks(),
            ticks_before,
            "idle plugin must not wake CPU for epoch ticks"
        );
    }

    #[test]
    fn abi_v2_renders_typed_json_without_dealloc() {
        let wasm = wat::parse_str(
            r#"(module
              (memory (export "memory") 1)
              (data (i32.const 4096) "{\"n\":42}")
              (func (export "input_buf") (param i32) (result i32) (i32.const 1024))
              (func (export "render_v2") (param i32) (result i64)
                (i64.or
                  (i64.shl (i64.const 4096) (i64.const 32))
                  (i64.const 8))))"#,
        )
        .unwrap();
        #[derive(serde::Deserialize, Debug, PartialEq, Eq)]
        struct Out {
            n: u32,
        }
        let engine = engine().unwrap();
        let mut p = plugin(&engine, &wasm);
        assert_eq!(p.render_json::<Out>(b"{}").unwrap(), Out { n: 42 });
    }

    #[test]
    fn oversized_wasm_and_table_or_memory_bombs_are_rejected() {
        let engine = engine().unwrap();
        let huge = vec![0u8; MAX_WASM_BYTES + 1];
        assert!(module(&engine, &huge).is_err());
        assert!(precompile(&engine, &huge).is_err());

        // Table bomb: attempts to grow table past TABLE_ELEMENTS_LIMIT.
        let table_bomb = wat::parse_str(
            r#"(module
              (memory (export "memory") 1)
              (table $t 1 funcref)
              (func (export "input_buf") (param i32) (result i32) (i32.const 0))
              (func (export "render_v2") (param i32) (result i64)
                (if (i32.eq (table.grow $t (ref.null func) (i32.const 20000)) (i32.const -1))
                  (then (unreachable)))
                (i64.const 0)))"#,
        )
        .unwrap();
        let mut p = plugin(&engine, &table_bomb);
        assert!(p.render(b"{}").is_err());
        assert!(p.is_poisoned());
    }

    #[test]
    fn from_precompiled_enforces_size_limit_and_oob_replies_are_rejected() {
        let engine = engine().unwrap();
        let huge = vec![0u8; MAX_WASM_BYTES + 1];
        // SAFETY: rejected by length guard before Module::deserialize is ever reached.
        let err = unsafe { Plugin::from_precompiled(&engine, &huge) }
            .err()
            .expect("oversized precompiled bytes must be rejected");
        assert!(err.to_string().contains("too large"), "{err}");

        // V1: memory is 2 pages (128 KiB), claimed length is within REPLY_LIMIT but out of bounds.
        let mut oob_v1 = plugin(&engine, &module_text(200_000, ""));
        let err = oob_v1.render(b"{}").unwrap_err();
        assert!(err.to_string().contains("out of bounds"), "{err}");
        assert!(oob_v1.is_poisoned());

        // V2: memory is 1 page (64 KiB), returned slice extends past memory size.
        let oob_v2_wasm = wat::parse_str(
            r#"(module
              (memory (export "memory") 1)
              (func (export "input_buf") (param i32) (result i32) (i32.const 1024))
              (func (export "render_v2") (param i32) (result i64)
                (i64.or
                  (i64.shl (i64.const 65000) (i64.const 32))
                  (i64.const 4096))))"#,
        )
        .unwrap();
        let mut oob_v2 = plugin(&engine, &oob_v2_wasm);
        let err = oob_v2.render(b"{}").unwrap_err();
        assert!(err.to_string().contains("out of bounds"), "{err}");
        assert!(oob_v2.is_poisoned());
    }

    #[test]
    fn dropping_the_last_owner_during_another_registry_access() {
        let engine = engine().unwrap();
        let ticker = watchdog_for(&engine).unwrap();
        let weak = Arc::downgrade(&ticker);
        let held = registry().lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = std::sync::mpsc::channel();
        let release = std::thread::spawn(move || {
            drop(ticker);
            let _ = tx.send(());
        });
        // Allow release to overlap the lookup. Only the result after join matters.
        let _ = rx.recv_timeout(Duration::from_millis(50));
        drop(held);
        release.join().unwrap();
        let list = registry().lock().unwrap_or_else(|e| e.into_inner());
        assert!(!list.iter().any(|(_, entry)| entry.ptr_eq(&weak)));
    }

    #[test]
    fn watchdog_registry_does_not_hold_strong_engine_references() {
        let (weak, engine_ref) = {
            let eng = engine().unwrap();
            let p = plugin(&eng, &module_text(2, ""));
            let peer = watchdog_for(&eng).unwrap();
            assert!(Arc::ptr_eq(&peer, &p.watchdog));
            (Arc::downgrade(&p.watchdog), eng.weak())
        };
        assert!(
            weak.upgrade().is_none(),
            "the last plugin must release its watchdog"
        );
        let list = registry().lock().unwrap_or_else(|e| e.into_inner());
        assert!(engine_ref.upgrade().is_none(), "the engine must drop too");
        assert!(
            !list.iter().any(|(_, entry)| entry.ptr_eq(&weak)),
            "this watchdog must be unregistered once its last plugin has dropped"
        );
    }
}
