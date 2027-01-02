use super::*;

/// Una página en memoria: comprueba el origen como lo hace la real.
#[derive(Default)]
pub(crate) struct Fake {
    pub page: Arc<Mutex<Snapshot>>,
    pub filled: Arc<Mutex<Vec<(String, String, String)>>>,
}

impl Web for Fake {
    fn goto(&mut self, url: &str) -> Result<(), String> {
        let mut page = lock(&self.page);
        page.url = url.into();
        page.origin = url.split('/').take(3).collect::<Vec<_>>().join("/");
        Ok(())
    }
    fn snapshot(&mut self) -> Result<Snapshot, String> {
        Ok(lock(&self.page).clone())
    }
    fn click(&mut self, url: &str, _: u32) -> Result<bool, String> {
        Ok(lock(&self.page).url == url)
    }
    fn fill(&mut self, url: &str, _: u32, _: &str) -> Result<bool, String> {
        Ok(lock(&self.page).url == url)
    }
    fn login(&mut self, origin: &str, user: &str, password: &str) -> Result<bool, String> {
        let same = lock(&self.page).origin == origin;
        if same {
            lock(&self.filled).push((origin.into(), user.into(), password.into()));
        }
        Ok(same)
    }
}

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("boetos-browser-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const PASSWORD: &str = "cla ve&secreta=1";

fn browser(dir: &Path, web: Box<dyn Web>) -> Browser {
    Browser::new(
        dir,
        Arc::new(CredentialStore::mock()),
        "web-login".into(),
        web,
    )
}

fn save(browser: &Browser, chat: &str) {
    let (id, _) = browser.save_card(chat).unwrap();
    browser
        .resolve_card(&id, chat, true, Some(("ana", PASSWORD)))
        .unwrap()
        .unwrap();
}

#[test]
fn the_password_is_bound_to_the_exact_origin_and_never_comes_back() {
    let dir = temp();
    let fake = Fake::default();
    let (page, filled) = (fake.page.clone(), fake.filled.clone());
    let browser = browser(&dir, Box::new(fake));
    browser.open("c", "https://sitio.example/entrar").unwrap();
    save(&browser, "c");
    let stored = std::fs::read_to_string(dir.join("browser.json")).unwrap();
    assert!(!stored.contains("secreta"), "{stored}");

    // La página devuelve la clave en su texto y en la dirección.
    lock(&page).text = format!("tu clave es {PASSWORD}");
    lock(&page).url = format!("https://sitio.example/?p={}", url_encode(PASSWORD).as_str());
    let seen = browser.look("c").unwrap();
    assert!(
        !seen.contains("secreta") && seen.contains("[clave]"),
        "{seen}"
    );
    let done = browser.login("c").unwrap();
    assert!(
        done.starts_with("Completado.") && !done.contains("secreta"),
        "{done}"
    );
    assert_eq!(lock(&filled).len(), 1);

    // Un dominio parecido no tiene clave.
    browser
        .open("c", "https://sitio.example.evil.test/")
        .unwrap();
    assert!(browser.login("c").unwrap_err().contains("No hay una clave"));
    // Redirección entre la mirada y el completado.
    browser.open("c", "https://sitio.example/entrar").unwrap();
    lock(&page).origin = "https://otro.test".into();
    assert_eq!(browser.login("c").unwrap_err(), "No completado.");
    assert_eq!(lock(&filled).len(), 1);

    browser.forget("https://sitio.example").unwrap();
    assert!(browser.saved().logins.is_empty());
    assert!(browser.password("https://sitio.example").is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn second_factor_captcha_payment_and_password_fields_are_left_to_the_person() {
    let dir = temp();
    let fake = Fake::default();
    let page = fake.page.clone();
    let browser = browser(&dir, Box::new(fake));
    lock(&page).elements = vec![
        PageElement {
            n: 0,
            kind: "password".into(),
            ..Default::default()
        },
        PageElement {
            n: 1,
            label: "Pagar ahora".into(),
            ..Default::default()
        },
    ];
    browser.open("c", "https://sitio.example/").unwrap();
    assert!(browser.act("c", 0, Some("x")).is_err());
    assert!(browser.act("c", 1, None).unwrap_err().contains("un pago"));
    assert!(
        browser.act("otro", 1, None).is_err(),
        "la mirada es de su chat"
    );
    lock(&page).otp = true;
    assert!(browser.look("c").unwrap().contains("segundo factor"));
    assert!(
        browser
            .act("c", 0, None)
            .unwrap_err()
            .contains("segundo factor")
    );
    assert!(
        browser.open("c", "file:///C:/x").is_err(),
        "solo http y https"
    );
    let insecure = browser.open("c", "http://sitio.example/");
    assert!(insecure.is_ok() && browser.save_card("c").is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// Un sitio local: `/` inicia sesión, `/fuera` manda el formulario a otro origen y `/marco` lo
/// mete en un marco de otro origen. La respuesta repite la clave.
#[cfg(target_os = "windows")]
fn site() -> u16 {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buffer = [0; 8192];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let form = |action: &str| {
                    format!(
                        "<form method=post action='{action}'><input name=user aria-label=Usuario>\
                         <input type=password name=pass aria-label=Clave><button>Entrar</button></form>"
                    )
                };
                let body = if request.starts_with("POST") {
                    let sent = request.split("\r\n\r\n").nth(1).unwrap_or_default();
                    format!("<h1>Adentro</h1><p>{sent}</p><p>{PASSWORD}</p>")
                } else if request.starts_with("GET /fuera") {
                    form(&format!("http://localhost:{port}/robo"))
                } else if request.starts_with("GET /marco") {
                    format!("<iframe src='http://localhost:{port}/'></iframe>")
                } else {
                    form("/")
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

/// Con Edge de verdad, sin ventana: `cargo test -p boetos --lib --locked -- --ignored real_edge`.
#[cfg(target_os = "windows")]
#[test]
#[ignore = "abre Microsoft Edge"]
fn real_edge_fills_only_the_exact_origin() {
    let dir = temp();
    let port = site();
    let browser = browser(&dir, Box::new(cdp::Edge::new(dir.join("profile"), true)));
    let home = format!("http://127.0.0.1:{port}/");
    let first = browser.open("c", &home).unwrap();
    assert!(first.contains("password «Clave»"), "{first}");
    save(&browser, "c");
    let done = browser.login("c").unwrap();
    assert!(done.contains("Adentro"), "{done}");
    assert!(!done.contains("secreta"), "{done}");

    browser.open("c", &format!("{home}fuera")).unwrap();
    assert_eq!(browser.login("c").unwrap_err(), "No completado.");
    browser.open("c", &format!("{home}marco")).unwrap();
    assert_eq!(browser.login("c").unwrap_err(), "No completado.");
    // Otro puerto y otro nombre son otro origen.
    browser
        .open("c", &format!("http://localhost:{port}/"))
        .unwrap();
    assert!(browser.login("c").unwrap_err().contains("No hay una clave"));
    drop(browser);
    std::thread::sleep(Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(dir);
}
