use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

pub const MAX_LINE_BYTES: usize = 4_096;

#[derive(Debug)]
pub enum EchoError {
    Io(std::io::Error),
    LineTooLong(usize),
}

impl From<std::io::Error> for EchoError {
    fn from(source: std::io::Error) -> Self {
        Self::Io(source)
    }
}

impl std::fmt::Display for EchoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(source) => write!(f, "echo io failed: {source}"),
            Self::LineTooLong(len) => write!(f, "echo line of {len} bytes exceeds {MAX_LINE_BYTES}"),
        }
    }
}

impl std::error::Error for EchoError {}

pub async fn echo_line<S>(stream: S) -> Result<usize, EchoError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let read = reader.read_line(&mut line).await?;
    if read > MAX_LINE_BYTES {
        return Err(EchoError::LineTooLong(read));
    }
    let mut stream = reader.into_inner();
    stream.write_all(line.as_bytes()).await?;
    stream.flush().await?;
    Ok(read)
}

pub async fn serve_one(listener: &tokio::net::TcpListener) -> Result<usize, EchoError> {
    let (stream, _peer) = listener.accept().await?;
    echo_line(stream).await
}
