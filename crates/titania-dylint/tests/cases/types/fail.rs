type Offset = isize;

pub struct Packet {
    pub size: usize,
    pub offsets: [Offset; 4],
}

pub enum Event {
    Counts(Option<usize>),
    Offset { value: isize },
}

pub fn count(packet: &Packet) -> usize {
    packet.size
}
