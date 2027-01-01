//! Imports by name, for any number of instances.

use std::future::Future;
use std::sync::Arc;

use hd_base::HashMap;

use crate::call::{HostFunc, Run};
use crate::code::Module;
use crate::instance::Given;
use crate::store::{AsContext, AsContextMut, Caller, StoreContextMut};
use crate::types::{FuncType, ImportType, Val};
use crate::{Engine, Error, Extern, Func, Instance, Result};

type Names<T> = HashMap<Arc<str>, HashMap<Arc<str>, Given<T>>>;

pub struct Linker<T: 'static> {
    engine: Engine,
    names: Names<T>,
    shadows: bool,
}

impl<T: 'static> Clone for Linker<T> {
    fn clone(&self) -> Linker<T> {
        Linker {
            engine: self.engine.clone(),
            names: self.names.clone(),
            shadows: self.shadows,
        }
    }
}

/// A boxed synchronous host callback for [`DirectImport::SyncFunc`].
pub type SyncHostFn<T> = Box<dyn Fn(Caller<'_, T>, &[Val], &mut [Val]) -> Result<()> + Send + Sync>;

/// A single resolved import passed directly to [`Linker::instantiate_direct`]
/// without populating intermediate hash tables.
pub enum DirectImport<T: 'static> {
    Extern(Extern),
    SyncFunc(FuncType, SyncHostFn<T>),
}

impl<T: 'static> Linker<T> {
    /// Instantiates `module` by resolving each import directly in module order,
    /// avoiding `Linker`'s nested hash maps and string-key allocations for
    /// single-shot non-durable runs.
    ///
    /// cost: O(module imports), zero hash tables.
    pub fn instantiate_direct(
        mut store: impl AsContextMut<Data = T>,
        module: &Module,
        mut resolve: impl FnMut(&mut StoreContextMut<'_, T>, ImportType<'_>) -> Result<DirectImport<T>>,
    ) -> Result<Instance> {
        let mut given = Vec::with_capacity(module.imports().len());
        let mut ctx = store.as_context_mut();
        for import in module.imports() {
            let item = match resolve(&mut ctx, import)? {
                DirectImport::Extern(ext) => Given::Extern(ext),
                DirectImport::SyncFunc(ty, func) => Given::Host(Arc::new(HostFunc {
                    ty,
                    run: Run::Sync(func),
                })),
            };
            given.push(item);
        }
        let (instance, start) = Instance::make(ctx.0, module, &given)?;
        if let Some(start) = start {
            start.call(store, &[], &mut [])?;
        }
        Ok(instance)
    }

    #[must_use]
    pub fn new(engine: &Engine) -> Linker<T> {
        Linker {
            engine: engine.clone(),
            names: HashMap::default(),
            shadows: false,
        }
    }

    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Whether a name may be defined again.
    pub fn allow_shadowing(&mut self, allow: bool) -> &mut Self {
        self.shadows = allow;
        self
    }

    fn insert(&mut self, module: &str, name: &str, given: Given<T>) -> Result<&mut Self> {
        if !self.names.contains_key(module) {
            self.names.insert(module.into(), HashMap::default());
        }
        let names = self.names.entry(module.into()).or_default();
        if !self.shadows && names.contains_key(name) {
            return Err(Error::msg(format!(
                "import of `{module}::{name}` defined twice"
            )));
        }
        names.insert(name.into(), given);
        Ok(self)
    }

    pub fn define(
        &mut self,
        _store: impl AsContext<Data = T>,
        module: &str,
        name: &str,
        value: impl Into<Extern>,
    ) -> Result<&mut Self> {
        self.insert(module, name, Given::Extern(value.into()))
    }

    pub fn func_new(
        &mut self,
        module: &str,
        name: &str,
        ty: FuncType,
        func: impl Fn(Caller<'_, T>, &[Val], &mut [Val]) -> Result<()> + Send + Sync + 'static,
    ) -> Result<&mut Self> {
        let func = HostFunc {
            ty,
            run: Run::Sync(Box::new(func)),
        };
        self.insert(module, name, Given::Host(Arc::new(func)))
    }

    /// Defines a function that may wait: the instance then waits, and no
    /// thread does.
    pub fn func_new_async<F>(
        &mut self,
        module: &str,
        name: &str,
        ty: FuncType,
        func: F,
    ) -> Result<&mut Self>
    where
        F: for<'a> Fn(
                Caller<'a, T>,
                &'a [Val],
                &'a mut [Val],
            ) -> Box<dyn Future<Output = Result<()>> + Send + 'a>
            + Send
            + Sync
            + 'static,
    {
        let func = HostFunc {
            ty,
            run: Run::Async(Box::new(func)),
        };
        self.insert(module, name, Given::Host(Arc::new(func)))
    }

    /// What a name is defined as.
    pub fn get(
        &self,
        mut store: impl AsContextMut<Data = T>,
        module: &str,
        name: &str,
    ) -> Result<Extern> {
        match self.names.get(module).and_then(|names| names.get(name)) {
            Some(Given::Extern(value)) => Ok(value.clone()),
            Some(Given::Host(func)) => Ok(Extern::Func(Func::of(
                store.as_context_mut().0,
                Arc::clone(func),
            ))),
            None => Err(Error::msg(format!(
                "`{module}::{name}` has not been defined"
            ))),
        }
    }

    /// Finds the imports of `module` once for all its instances.
    pub fn instantiate_pre(&self, module: &Module) -> Result<InstancePre<T>> {
        let given = module.imports().map(|import| {
            let names = self.names.get(import.module());
            names
                .and_then(|names| names.get(import.name()))
                .cloned()
                .ok_or_else(|| {
                    let (module, name) = (import.module(), import.name());
                    Error::msg(format!(
                        "unknown import: `{module}::{name}` has not been defined"
                    ))
                })
        });
        InstancePre::of(module, given.collect::<Result<_>>()?)
    }

    pub fn instantiate(
        &self,
        store: impl AsContextMut<Data = T>,
        module: &Module,
    ) -> Result<Instance> {
        self.instantiate_pre(module)?.instantiate(store)
    }

    pub async fn instantiate_async(
        &self,
        store: impl AsContextMut<Data = T>,
        module: &Module,
    ) -> Result<Instance>
    where
        T: Send,
    {
        self.instantiate_pre(module)?.instantiate_async(store).await
    }
}

/// A module with its imports.
pub struct InstancePre<T: 'static> {
    module: Module,
    given: Arc<[Given<T>]>,
}

impl<T: 'static> Clone for InstancePre<T> {
    fn clone(&self) -> InstancePre<T> {
        InstancePre {
            module: self.module.clone(),
            given: Arc::clone(&self.given),
        }
    }
}

impl<T: 'static> InstancePre<T> {
    pub(crate) fn of(module: &Module, given: Arc<[Given<T>]>) -> Result<InstancePre<T>> {
        let (takes, has) = (module.imports().len(), given.len());
        if takes != has {
            return Err(Error::msg(format!("expected {takes} imports, found {has}")));
        }
        Ok(InstancePre {
            module: module.clone(),
            given,
        })
    }

    #[must_use]
    pub fn module(&self) -> &Module {
        &self.module
    }

    pub fn instantiate(&self, mut store: impl AsContextMut<Data = T>) -> Result<Instance> {
        let (instance, start) =
            Instance::make(store.as_context_mut().0, &self.module, &self.given)?;
        if let Some(start) = start {
            start.call(store, &[], &mut [])?;
        }
        Ok(instance)
    }

    pub async fn instantiate_async(
        &self,
        mut store: impl AsContextMut<Data = T>,
    ) -> Result<Instance>
    where
        T: Send,
    {
        let (instance, start) =
            Instance::make(store.as_context_mut().0, &self.module, &self.given)?;
        if let Some(start) = start {
            start.call_async(store, &[], &mut []).await?;
        }
        Ok(instance)
    }
}
