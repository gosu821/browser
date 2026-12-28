//! Chuyển URL cho cửa sổ đang chạy, để bấm liên kết ở ứng dụng khác mở ra tab mới.

use std::{path::Path, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    runtime::Handle,
    time,
};

use crate::{CoreError, CoreEvent, CoreSink};

const MAX_MESSAGE: u64 = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(3);

/// Gửi `urls` tới cửa sổ đang dùng hồ sơ ở `root`. Danh sách rỗng chỉ đưa cửa sổ lên trước.
pub fn hand_over(root: &Path, urls: &[String]) -> Result<(), CoreError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(CoreError::Runtime)?;
    let message = urls.join("\n");
    runtime.block_on(async {
        let send = async {
            let mut stream = platform::connect(root).await?;
            stream.write_all(message.as_bytes()).await?;
            stream.shutdown().await
        };
        match time::timeout(TIMEOUT, send).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(CoreError::ProfileInUse),
        }
    })
}

/// Lắng nghe yêu cầu từ các tiến trình mở sau.
pub fn listen(root: &Path, runtime: &Handle, sink: CoreSink) {
    let root = root.to_owned();
    runtime.spawn(async move {
        if let Err(error) = platform::serve(&root, sink).await {
            tracing::warn!(%error, "không nhận được liên kết từ ứng dụng khác");
        }
    });
}

async fn receive(stream: impl AsyncRead + Unpin, sink: CoreSink) {
    let mut message = String::new();
    let mut stream = stream.take(MAX_MESSAGE);
    let read = time::timeout(TIMEOUT, stream.read_to_string(&mut message)).await;
    if matches!(read, Ok(Ok(_))) {
        sink(CoreEvent::OpenRequested(
            message.lines().map(str::to_owned).collect(),
        ));
    }
}

#[cfg(unix)]
mod platform {
    use std::{fs, io, path::PathBuf};

    use tokio::net::{UnixListener, UnixStream};

    use super::*;

    /// Thư mục hồ sơ có quyền 0700 nên người dùng khác không kết nối được.
    fn socket(root: &Path) -> PathBuf {
        root.join("open.sock")
    }

    pub async fn connect(root: &Path) -> io::Result<UnixStream> {
        UnixStream::connect(socket(root)).await
    }

    pub async fn serve(root: &Path, sink: CoreSink) -> io::Result<()> {
        let path = socket(root);
        // Ta đang giữ khóa hồ sơ, nên socket còn sót lại là của tiến trình đã chết.
        if path.exists() {
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        loop {
            let (stream, _) = listener.accept().await?;
            tokio::spawn(receive(stream, sink.clone()));
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::io;

    use sha2::{Digest, Sha256};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    use super::*;

    fn pipe_name(root: &Path) -> String {
        let digest = Sha256::digest(root.to_string_lossy().as_bytes());
        let id: String = digest
            .iter()
            .take(12)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!(r"\\.\pipe\oxide-{id}")
    }

    pub async fn connect(root: &Path) -> io::Result<NamedPipeClient> {
        ClientOptions::new().open(pipe_name(root))
    }

    pub async fn serve(root: &Path, sink: CoreSink) -> io::Result<()> {
        let name = pipe_name(root);
        // `first_pipe_instance` ngăn chương trình khác tạo trước ống cùng tên để nghe lén.
        let mut server: NamedPipeServer = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&name)?;
        loop {
            server.connect().await?;
            let next = ServerOptions::new().create(&name)?;
            tokio::spawn(receive(std::mem::replace(&mut server, next), sink.clone()));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};

    use super::*;

    #[test]
    fn urls_reach_the_running_instance() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(
            hand_over(root.path(), &[]),
            Err(CoreError::ProfileInUse)
        ));

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (sender, received) = mpsc::channel();
        let sender = Mutex::new(sender);
        listen(
            root.path(),
            runtime.handle(),
            Arc::new(move |event| {
                if let CoreEvent::OpenRequested(urls) = event {
                    sender.lock().unwrap().send(urls).unwrap();
                }
            }),
        );
        while !root.path().join("open.sock").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let urls = ["https://a.vn/".to_owned(), "https://b.vn/".to_owned()];
        hand_over(root.path(), &urls).unwrap();
        assert_eq!(received.recv_timeout(TIMEOUT).unwrap(), urls);
    }
}
