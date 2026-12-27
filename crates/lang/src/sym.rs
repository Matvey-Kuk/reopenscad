//! Interned identifiers. Process-wide, so symbols from every file compare equal.

use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sym(pub u32);

struct Interner {
    map: HashMap<&'static str, u32>,
    names: Vec<&'static str>,
}

fn interner() -> &'static RwLock<Interner> {
    static I: OnceLock<RwLock<Interner>> = OnceLock::new();
    I.get_or_init(|| RwLock::new(Interner { map: HashMap::new(), names: Vec::new() }))
}

impl Sym {
    pub fn new(s: &str) -> Sym {
        {
            let i = interner().read().unwrap();
            if let Some(&id) = i.map.get(s) {
                return Sym(id);
            }
        }
        let mut i = interner().write().unwrap();
        if let Some(&id) = i.map.get(s) {
            return Sym(id);
        }
        let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
        let id = i.names.len() as u32;
        i.names.push(leaked);
        i.map.insert(leaked, id);
        Sym(id)
    }
    pub fn as_str(self) -> &'static str {
        interner().read().unwrap().names[self.0 as usize]
    }
    pub fn is_special(self) -> bool {
        self.as_str().starts_with('$')
    }
}

impl fmt::Debug for Sym {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}
impl fmt::Display for Sym {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Default)]
pub struct SymHasher(u64);
impl Hasher for SymHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = (n as u64).wrapping_mul(0x9E3779B97F4A7C15);
    }
}
pub type SymMap<V> = HashMap<Sym, V, BuildHasherDefault<SymHasher>>;
pub type SymSet = std::collections::HashSet<Sym, BuildHasherDefault<SymHasher>>;
