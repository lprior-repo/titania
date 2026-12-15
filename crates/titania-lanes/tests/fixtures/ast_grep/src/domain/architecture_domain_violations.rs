use rand::thread_rng;
use std::env::var;
use std::fs::read_to_string;
use std::net::TcpStream;
use std::process::Command;
use std::sync::Mutex;
use std::time::SystemTime;
use tokio::task;

pub static mut CALLS: i32 = 0;

pub async fn spawn_work() {
    let _handle = task::spawn(async {});
}

pub fn load_config() -> std::io::Result<String> {
    let path = var("CONFIG_PATH").map_err(std::io::Error::other)?;
    read_to_string(path)
}

pub fn wall_clock() -> SystemTime {
    SystemTime::now()
}

pub fn pick_seed() -> u32 {
    let _rng = thread_rng();
    1
}

pub fn list_dir() -> std::io::Result<std::process::Child> {
    Command::new("ls").spawn()
}

pub fn guarded(lock: &Mutex<i32>) -> Option<i32> {
    let _connection = TcpStream::connect("127.0.0.1:80").ok();
    lock.lock().ok().map(|guard| *guard)
}
