use std::marker::PhantomData as Marker;

pub struct Packet<const N: usize> {
    pub bytes: [u8; N],
    pub marker: Marker<Option<isize>>,
}

pub enum Event {
    Counts([u32; 4usize]),
    Offset { value: Option<i64> },
}

pub fn lookup(bytes: &[u8], index: usize) -> Option<u8> {
    let local: usize = index;
    bytes.get(local).copied()
}

#[cfg(test)]
pub mod tests {
    pub struct Native(pub usize);
}
