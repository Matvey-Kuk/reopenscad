//! Lexical scopes. The names a scope assigns are known from the syntax, so a scope is a fixed
//! set of write-once slots. That makes scopes shareable between threads and lets "used before it
//! is assigned" be told apart from "unknown name".

use crate::ast::{Defs, FuncDef, ModuleDef};
use crate::sym::{Sym, SymMap};
use crate::value::Value;
use std::sync::{Arc, OnceLock};

/// The names a scope assigns, in slot order. Large tables get an index.
#[derive(Debug, Default)]
pub struct NameTable {
    pub list: Vec<Sym>,
    map: Option<SymMap<u32>>,
}

impl NameTable {
    pub fn new(list: Vec<Sym>) -> Arc<NameTable> {
        let map = if list.len() > 8 { Some(list.iter().enumerate().map(|(i, s)| (*s, i as u32)).collect()) } else { None };
        Arc::new(NameTable { list, map })
    }
    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Sym> {
        self.list.iter()
    }
    #[inline]
    fn position(&self, name: Sym) -> Option<usize> {
        match &self.map {
            Some(m) => m.get(&name).map(|i| *i as usize),
            None => self.list.iter().position(|n| *n == name),
        }
    }
}

#[derive(Debug)]
enum Names {
    Shared(Arc<NameTable>),
    One(Sym),
}

const INLINE: usize = 3;

#[derive(Debug)]
enum Slots {
    Inline([OnceLock<Value>; INLINE]),
    Heap(Box<[OnceLock<Value>]>),
}

impl Slots {
    #[inline]
    fn get(&self, i: usize) -> &OnceLock<Value> {
        match self {
            Slots::Inline(a) => &a[i],
            Slots::Heap(b) => &b[i],
        }
    }
}

#[derive(Debug)]
pub struct Scope {
    pub parent: Option<Arc<Scope>>,
    names: Names,
    slots: Slots,
    pub defs: Option<Arc<Defs>>,
    /// Scopes of files brought in with `use`: only their definitions are visible.
    pub uses: Vec<Arc<Scope>>,
}

pub enum Lookup<'a> {
    Found(&'a Value),
    /// The name belongs to a scope but has no value yet.
    Unassigned,
    Missing,
}

impl Scope {
    pub fn new(parent: Option<Arc<Scope>>, names: Arc<NameTable>, defs: Option<Arc<Defs>>, uses: Vec<Arc<Scope>>) -> Scope {
        let slots = if names.len() <= INLINE {
            Slots::Inline([OnceLock::new(), OnceLock::new(), OnceLock::new()])
        } else {
            Slots::Heap((0..names.len()).map(|_| OnceLock::new()).collect())
        };
        Scope { parent, names: Names::Shared(names), slots, defs, uses }
    }
    pub fn one(parent: Arc<Scope>, name: Sym, value: Value) -> Scope {
        Scope { parent: Some(parent), names: Names::One(name), slots: Slots::Inline([OnceLock::from(value), OnceLock::new(), OnceLock::new()]), defs: None, uses: Vec::new() }
    }
    pub fn names(&self) -> &[Sym] {
        match &self.names {
            Names::Shared(n) => &n.list,
            Names::One(s) => std::slice::from_ref(s),
        }
    }
    pub fn set(&self, slot: usize, v: Value) {
        let _ = self.slots.get(slot).set(v);
    }
    pub fn slot(&self, slot: usize) -> Option<&Value> {
        self.slots.get(slot).get()
    }
    pub fn lookup(&self, name: Sym) -> Lookup<'_> {
        let mut s = self;
        loop {
            let pos = match &s.names {
                Names::One(n) => {
                    if *n == name {
                        Some(0)
                    } else {
                        None
                    }
                }
                Names::Shared(t) => t.position(name),
            };
            if let Some(i) = pos {
                return match s.slots.get(i).get() {
                    Some(v) => Lookup::Found(v),
                    None => Lookup::Unassigned,
                };
            }
            match &s.parent {
                Some(p) => s = p,
                None => return Lookup::Missing,
            }
        }
    }
    /// Value of a name assigned directly in this scope.
    pub fn local(&self, name: Sym) -> Option<&Value> {
        self.names().iter().position(|n| *n == name).and_then(|i| self.slots.get(i).get())
    }
    /// Every variable name visible from here, for suggestions.
    pub fn visible_names(&self) -> Vec<Sym> {
        let mut out = Vec::new();
        let mut s = Some(self);
        while let Some(sc) = s {
            out.extend_from_slice(sc.names());
            s = sc.parent.as_deref();
        }
        out
    }
}

pub fn find_func<'a>(scope: &'a Arc<Scope>, name: Sym) -> Option<(&'a Arc<FuncDef>, &'a Arc<Scope>)> {
    let mut s = scope;
    loop {
        if let Some(d) = &s.defs {
            if let Some(f) = d.funcs.get(&name) {
                return Some((f, s));
            }
        }
        for u in &s.uses {
            if let Some(f) = u.defs.as_ref().and_then(|d| d.funcs.get(&name)) {
                return Some((f, u));
            }
        }
        match &s.parent {
            Some(p) => s = p,
            None => return None,
        }
    }
}

pub fn find_module<'a>(scope: &'a Arc<Scope>, name: Sym) -> Option<(&'a Arc<ModuleDef>, &'a Arc<Scope>)> {
    let mut s = scope;
    loop {
        if let Some(d) = &s.defs {
            if let Some(f) = d.modules.get(&name) {
                return Some((f, s));
            }
        }
        for u in &s.uses {
            if let Some(f) = u.defs.as_ref().and_then(|d| d.modules.get(&name)) {
                return Some((f, u));
            }
        }
        match &s.parent {
            Some(p) => s = p,
            None => return None,
        }
    }
}

/// Names of every user function or module visible from a scope.
pub fn visible_defs(scope: &Arc<Scope>, modules: bool) -> Vec<Sym> {
    let mut out = Vec::new();
    let mut s = Some(scope);
    while let Some(sc) = s {
        let mut add = |d: &Defs| {
            if modules {
                out.extend(d.modules.keys().copied());
            } else {
                out.extend(d.funcs.keys().copied());
            }
        };
        if let Some(d) = &sc.defs {
            add(d);
        }
        for u in &sc.uses {
            if let Some(d) = &u.defs {
                add(d);
            }
        }
        s = sc.parent.as_ref();
    }
    out
}
