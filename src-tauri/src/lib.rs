use async_imap::Client;
use async_native_tls::TlsConnector;
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncReadCompatExt; 

#[tauri::command]
async fn test_imap_connection(
    host: String,
    port: u16,
    login: String,
    password: String,
) -> Result<String, String> {
    // 1. Устанавливаем TCP-соединение
    let tcp_stream = match TcpStream::connect((host.as_str(), port)).await {
        Ok(stream) => stream,
        Err(e) => return Err(format!("Ошибка сети: не удалось подключиться к {}:{}. {}", host, port, e)),
    };

    // 2. СРАЗУ конвертируем поток для совместимости
    let compat_stream = tcp_stream.compat();

    // 3. Теперь передаем конвертированный поток в TLS
    let tls = TlsConnector::new().danger_accept_invalid_certs(true);
    let tls_stream = match tls.connect(host.as_str(), compat_stream).await {
        Ok(stream) => stream,
        Err(e) => return Err(format!("Ошибка TLS: {}", e)),
    };

    // 4. Создаем клиент и логинимся
    let mut client = Client::new(tls_stream);
    
        match client.login(&login, &password).await {
        Ok(mut session) => {
            // session — это аутентифицированная сессия, у неё есть метод logout()
            let _ = session.logout().await;
            Ok("Успешное подключение! Логин и пароль верны.".to_string())
        }
        Err((e, _)) => Err(format!("Ошибка авторизации: неверный логин или пароль. Детали: {}", e)),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![test_imap_connection])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}