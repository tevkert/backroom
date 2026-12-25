//! Builders.

/// A gadget with a name.
pub struct Gadget {
    /// What people call it.
    pub name: String,
    pub size: u32,
    secret: bool,
}

impl Gadget {
    /// A new gadget.
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), size: 0, secret: false }
    }

    pub fn size(mut self, size: u32) -> Self {
        self.size = size;
        self
    }

    fn private(&self) -> bool {
        self.secret
    }
}

impl Gadget {
    /// Set in place.
    pub fn tweak(&mut self) -> &mut Self {
        let _ = self.private();
        self
    }
}

impl Clone for Gadget {
    fn clone(&self) -> Self {
        Self { name: self.name.clone(), size: self.size, secret: self.secret }
    }
}

pub struct Pair(pub u8, u8);
