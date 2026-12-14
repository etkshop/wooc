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
    let tls = TlsConnector::new();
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
        .manage(Listener::default())
        .invoke_handler(tauri::generate_handler![test_imap_connection, start_listening, stop_listening])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
use futures_util::TryStreamExt;
use serde::Serialize;
use std::{collections::HashSet, sync::Mutex, time::Duration};
use tauri::{Emitter, State};
use tauri::async_runtime::JoinHandle;

#[derive(Default)]
struct Listener(Mutex<Option<(String, JoinHandle<()>)>>);

#[derive(Clone, Serialize)]
struct Incoming {
    account: String,
    key: String,
    sender: String,
    address: String,
    subject: String,
    date: String,
    unread: bool,
}

#[tauri::command]
fn stop_listening(token: String, state: State<'_, Listener>) -> Result<(), String> {
    let mut slot = state.0.lock().map_err(|e| e.to_string())?;
    if slot.as_ref().is_some_and(|(current, _)| current == &token) {
        if let Some((_, task)) = slot.take() { task.abort(); }
    }
    Ok(())
}

#[tauri::command]
async fn start_listening(host: String, port: u16, login: String, password: String,
    since: String, token: String, app_handle: tauri::AppHandle,
    state: State<'_, Listener>) -> Result<(), String> {
    if !since.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || since.len() > 11 {
        return Err("Invalid IMAP date".into());
    }
    let mut slot = state.0.lock().map_err(|e| e.to_string())?;
    if let Some((_, task)) = slot.take() { task.abort(); }
    let task_token = token.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut seen = HashSet::new();
        loop {
            let result: Result<(), String> = async {
                let tcp = tokio::time::timeout(Duration::from_secs(30), TcpStream::connect((host.as_str(), port)))
                    .await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
                let tls = TlsConnector::new().connect(host.as_str(), tcp.compat()).await.map_err(|e| e.to_string())?;
                let mut session = Client::new(tls).login(&login, &password).await.map_err(|(e, _)| e.to_string())?;
                let mailbox = session.select("INBOX").await.map_err(|e| e.to_string())?;
                let validity = mailbox.uid_validity.ok_or("Missing UIDVALIDITY")?;
                loop {
                    let ids = session.uid_search(format!("SINCE {}", since)).await.map_err(|e| e.to_string())?;
                    let mut pending: Vec<_> = ids.into_iter().filter(|uid| !seen.contains(&(validity, *uid))).collect();
                    pending.sort_unstable();
                    for uid in pending {
                        let mut stream = session.uid_fetch(uid.to_string(), "(UID ENVELOPE FLAGS)").await.map_err(|e| e.to_string())?;
                        while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
                            let Some(env) = item.envelope() else { continue };
                            let from = env.from.as_ref().and_then(|v| v.first());
                            let decode = |v: Option<&[u8]>| v.map(|s| String::from_utf8_lossy(s).into_owned()).unwrap_or_default();
                            let address = from.map(|a| format!("{}@{}", decode(a.mailbox.as_deref()), decode(a.host.as_deref()))).unwrap_or_default();
                            let name = from.map(|a| decode(a.name.as_deref())).unwrap_or_default();
                            let payload = Incoming {
                                account: task_token.clone(), key: format!("{}:{}", validity, uid),
                                sender: if name.is_empty() { address.clone() } else { name },
                                address, subject: decode(env.subject.as_deref()), date: decode(env.date.as_deref()),
                                unread: !item.flags().any(|f| f == async_imap::types::Flag::Seen),
                            };
                            app_handle.emit("new-email", payload).map_err(|e| e.to_string())?;
                            seen.insert((validity, uid));
                        }
                    }
                    let mut idle = session.idle();
                    idle.init().await.map_err(|e| e.to_string())?;
                    {
                        let (wait, _interrupt) = idle.wait_with_timeout(Duration::from_secs(60));
                        wait.await.map_err(|e| e.to_string())?;
                    }
                    session = idle.done().await.map_err(|e| e.to_string())?;
                }
            }.await;
            if let Err(error) = result {
                log::warn!("IMAP listener: {}", error);
                let _ = app_handle.emit("imap-listener-error", "IMAP disconnected; retrying");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    // Tauri's runtime returns its own JoinHandle wrapper.
    *slot = Some((token, task));
    Ok(())
}
