use boetos_tasks::*;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Deja `definition` aislada. El id es único para que cada prueba tenga su contenedor.
#[cfg(windows)]
fn isolate(definition: &mut McpServerDefinition, network: bool, folders: Vec<SandboxFolder>) {
    definition.item = format!(
        "prueba-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    definition.sandbox = Some(McpSandbox { network, folders });
}

/// Carpeta de datos con la de los servidores adentro, como en la app.
#[cfg(windows)]
fn data() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let servers = dir.path().join("datos").join("mcp");
    std::fs::create_dir_all(&servers).unwrap();
    (dir, servers)
}

/// Da de baja el servidor de una prueba: retira permisos y borra su contenedor.
#[cfg(windows)]
async fn discard(servers: &std::path::Path, definition: &McpServerDefinition) {
    let db = Arc::new(
        SqliteRepository::open(servers.join(format!("{}.db", definition.item)))
            .await
            .unwrap(),
    );
    let gateway = ToolGateway::new(db, McpStdio::new(servers), Vec::new, || 100);
    let item = CatalogItem {
        id: definition.item.clone(),
        name: "Prueba".into(),
        kind: CatalogKind::McpServer,
        version: "1".into(),
        read_only: false,
    };
    gateway.register(item, definition.clone()).await.unwrap();
    gateway.remove(definition.item.clone()).await.unwrap();
}

/// Las entradas de contenedores (`S-1-15-2-…`) en los permisos de `path`.
#[cfg(windows)]
fn containers(path: &std::path::Path) -> usize {
    let out = std::process::Command::new("icacls")
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .matches("S-1-15-2-")
        .count()
}

/// Usa Node del proyecto como servidor local; no requiere descargar paquetes.
fn server(mode: &str) -> McpServerDefinition {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    McpServerDefinition {
        command: String::from_utf8(node.stdout).unwrap().trim().into(),
        args: vec![
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_fixture.cjs").into(),
            mode.into(),
        ],
        ..Default::default()
    }
}

#[cfg(windows)]
#[tokio::test]
async fn an_isolated_server_only_reaches_what_the_person_allowed() {
    let (dir, servers) = data();
    let secret = dir.path().join("private.txt");
    std::fs::write(&secret, "original").unwrap();
    let folder = |name: &str, write: bool| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("a.txt"), name).unwrap();
        SandboxFolder {
            path: allowed_folder(&path, servers.parent().unwrap())
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            write,
        }
    };
    let (read, write) = (folder("lectura", false), folder("escritura", true));
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut definition = server("ok");
    let script = r#"
        const fs=require('fs'),net=require('net');
        function attempt(f){try{f();return 'allowed'}catch(e){return e.code}}
        require('readline').createInterface({input:process.stdin}).on('line',line=>{
            const {method,id,params}=JSON.parse(line);
            const reply=result=>console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
            if(method==='server/discover')return console.log(JSON.stringify({jsonrpc:'2.0',id,error:{code:-32601,message:'no'}}));
            if(method==='initialize')return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}});
            if(method==='notifications/initialized')return;
            const {file,read,write,port}=params.arguments;
            const r={
                secretRead:attempt(()=>fs.readFileSync(file)),
                secretWrite:attempt(()=>fs.writeFileSync(file,'changed')),
                own:attempt(()=>fs.writeFileSync('local.txt','changed')),
                shim:attempt(()=>fs.writeFileSync(/"(.+)"/.exec(process.env.NODE_OPTIONS)[1],'changed')),
                readRead:attempt(()=>fs.readFileSync(read+'/a.txt')),
                readWrite:attempt(()=>fs.writeFileSync(read+'/a.txt','changed')),
                writeWrite:attempt(()=>fs.writeFileSync(write+'/a.txt','changed')),
                realpath:attempt(()=>fs.realpathSync(write)),
                literal:process.env.LITERAL,
                key:process.env.KEY?.length,
                home:process.env.USERPROFILE===process.cwd(),
                leaked:process.env.BOETOS_PRUEBA_FUGA??null};
            const end=status=>reply({content:[{type:'text',text:JSON.stringify({...r,loopback:status})}]});
            net.connect(port,'127.0.0.1',()=>end('allowed')).once('error',e=>end(e.code));
        });
    "#;
    definition.args = vec!["-e".into(), script.replace('\n', " ")];
    definition.env = vec![("LITERAL".into(), "valor".into())];
    definition.secret_env = vec!["KEY".into()];
    definition.secrets = vec![("KEY".into(), "clave-secreta".into())];
    // Con internet permitida: localhost tiene que seguir cerrado.
    isolate(&mut definition, true, vec![read.clone(), write.clone()]);
    // SAFETY: ninguna otra prueba lee esta variable.
    unsafe { std::env::set_var("BOETOS_PRUEBA_FUGA", "1") };
    let token = CancellationToken::new();
    let outcome = McpStdio::new(&servers)
        .call_tool(
            &definition,
            "probe",
            &json!({"file":secret,"read":read.path,"write":write.path,"port":port}),
            &token,
        )
        .await
        .unwrap();
    let report: serde_json::Value = serde_json::from_str(&outcome.text()).unwrap();
    for closed in ["secretRead", "secretWrite", "shim", "readWrite"] {
        assert!(
            report[closed] == "EPERM" || report[closed] == "EACCES",
            "{closed}: {report}"
        );
    }
    for open in ["own", "readRead", "writeWrite", "realpath"] {
        assert_eq!(report[open], "allowed", "{open}: {report}");
    }
    assert_eq!(report["literal"], "valor");
    assert_eq!(report["key"], 13);
    assert_eq!(report["home"], true);
    assert_eq!(report["leaked"], serde_json::Value::Null);
    assert_ne!(report["loopback"], "allowed");
    let text = |folder: &SandboxFolder| {
        std::fs::read_to_string(std::path::Path::new(&folder.path).join("a.txt")).unwrap()
    };
    assert_eq!(
        (text(&read), text(&write)),
        ("lectura".into(), "changed".into())
    );
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "original");

    let folders = [read, write].map(|folder| std::path::PathBuf::from(folder.path));
    assert!(folders.iter().all(|path| containers(path) == 1));
    let home = servers.join(&definition.item);
    assert!(home.is_dir());
    discard(&servers, &definition).await;
    assert!(
        folders.iter().all(|path| containers(path) == 0),
        "quedó un permiso"
    );
    assert!(!home.exists());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

/// Catálogo controlado para verificar la admisión sin red ni proveedor real.
fn models() -> Vec<ModelOption> {
    vec![ModelOption {
        provider_id: "local".into(),
        model: "test".into(),
        reasoning: vec![ReasoningLevel::Medium],
    }]
}

/// Abre una sesión nueva sobre el mismo archivo, sin volver a registrar permisos.
async fn open(dir: &tempfile::TempDir) -> (Arc<SqliteRepository>, ToolGateway) {
    let db = Arc::new(
        SqliteRepository::open(dir.path().join("tasks.db"))
            .await
            .unwrap(),
    );
    let gateway = ToolGateway::new(db.clone(), McpStdio::new(dir.path()), models, || 100);
    (db, gateway)
}

/// Registra y descubre el servidor del escenario sin asignaciones ni habilitaciones.
async fn setup(g: &ToolGateway, mode: &str) -> ToolDescriptor {
    let item = CatalogItem {
        id: "srv".into(),
        name: "Servidor".into(),
        kind: CatalogKind::McpServer,
        version: "1.2".into(),
        read_only: false,
    };
    g.register(item.clone(), server(mode)).await.unwrap();
    assert!(matches!(
        g.register(item, server(mode)).await,
        Err(RepositoryError::RequestConflict)
    ));
    g.refresh("srv".into(), &CancellationToken::new())
        .await
        .unwrap()
        .remove(0)
}

#[tokio::test]
async fn persisted_grants_require_exact_approval_and_leave_redacted_history() {
    let dir = tempfile::tempdir().unwrap();
    let token = CancellationToken::new();
    let args = json!({"text":"secret-123"});
    {
        let (db, g) = open(&dir).await;
        let tool = setup(&g, "ok").await;
        db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
            .await
            .unwrap();
        assert!(matches!(
            g.invoke(
                PREDEFINED_FAST_ID.into(),
                "srv".into(),
                "echo".into(),
                args.clone(),
                &token,
                async |_| panic!()
            )
            .await,
            Err(GatewayError::Denied)
        ));
        g.set_enabled("srv".into(), tool, true).await.unwrap();
        assert!(matches!(
            g.invoke(
                PREDEFINED_FAST_ID.into(),
                "srv".into(),
                "echo".into(),
                args.clone(),
                &token,
                async |_| false
            )
            .await,
            Err(GatewayError::Declined)
        ));
        let out = g
            .invoke(
                PREDEFINED_FAST_ID.into(),
                "srv".into(),
                "echo".into(),
                args.clone(),
                &token,
                async |p| {
                    assert_eq!(p.arguments, args);
                    assert_eq!(p.item.version, "1.2");
                    assert_eq!(p.descriptor.name, "echo");
                    true
                },
            )
            .await
            .unwrap();
        assert_eq!(out.text(), "secret-123");
    }
    let (db, g) = open(&dir).await;
    let log = g.audit(10).await.unwrap();
    assert_eq!(
        g.tools("srv".into())
            .await
            .unwrap()
            .iter()
            .map(|(t, on)| (t.name.as_str(), *on))
            .collect::<Vec<_>>(),
        [("echo", true), ("fail", false)]
    );
    assert_eq!(
        log.iter()
            .map(|r| (r.state.as_str(), r.approved))
            .collect::<Vec<_>>(),
        [("succeeded", true), ("declined", false), ("denied", false)]
    );
    assert!(!serde_json::to_string(&log).unwrap().contains("secret-123"));
    db.revoke_item_everywhere("srv").await.unwrap();
    assert!(matches!(
        g.invoke(
            PREDEFINED_FAST_ID.into(),
            "srv".into(),
            "echo".into(),
            args.clone(),
            &token,
            async |_| panic!()
        )
        .await,
        Err(GatewayError::Denied)
    ));
    db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
        .await
        .unwrap();
    assert!(matches!(
        g.invoke(
            PREDEFINED_FAST_ID.into(),
            "srv".into(),
            "echo".into(),
            args,
            &token,
            async |_| {
                db.revoke_item(PREDEFINED_FAST_ID, "srv").await.unwrap();
                db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
                    .await
                    .unwrap();
                true
            }
        )
        .await,
        Err(GatewayError::Denied)
    ));
    g.remove("srv".into()).await.unwrap();
    assert!(
        db.effective_items(PREDEFINED_FAST_ID, 100)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(g.audit(1).await.unwrap()[0].state, "revoked");
}

#[tokio::test]
async fn expired_profile_and_removed_model_block_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = open(&dir).await;
    let tool = setup(&g, "watch").await;
    g.set_enabled("srv".into(), tool, true).await.unwrap();
    let p = Profile {
        id: "temp".into(),
        kind: ProfileKind::Temporary,
        prompt: Some("Revisar".into()),
        expires_at: Some(101),
        ..predefined_profiles(&models()[0]).remove(0)
    };
    db.add_profile(&p, &models(), 100).await.unwrap();
    db.assign_item("temp", "srv", 100).await.unwrap();
    let token = CancellationToken::new();
    for (catalog, now) in [(models(), 101), (vec![], 100)] {
        let g = ToolGateway::new(
            db.clone(),
            McpStdio::new(dir.path()),
            move || catalog.clone(),
            move || now,
        );
        assert!(matches!(
            g.invoke(
                "temp".into(),
                "srv".into(),
                "echo".into(),
                json!({}),
                &token,
                async |_| panic!()
            )
            .await,
            Err(GatewayError::Denied)
        ));
    }
    assert!(!dir.path().join("called").exists());
    assert_eq!(g.audit(5).await.unwrap().len(), 2);
}

#[tokio::test]
async fn abandoned_approval_is_not_resumed_on_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (db, g) = open(&dir).await;
        let tool = setup(&g, "watch").await;
        db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
            .await
            .unwrap();
        g.set_enabled("srv".into(), tool, true).await.unwrap();
        let token = CancellationToken::new();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let pending = g.invoke(
            PREDEFINED_FAST_ID.into(),
            "srv".into(),
            "echo".into(),
            json!({}),
            &token,
            async move |_| {
                tx.send(()).unwrap();
                std::future::pending().await
            },
        );
        tokio::select! {
            r=rx=>r.unwrap(),
            r=pending=>panic!("{r:?}"),
        }
    }
    let (_, g) = open(&dir).await;
    let log = g.audit(1).await.unwrap();
    assert_eq!(log[0].state, "interrupted");
    assert!(!log[0].approved);
    assert!(!dir.path().join("called").exists());
}

#[tokio::test]
async fn revoking_during_call_interrupts_the_wait_even_after_reassignment() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = open(&dir).await;
    let tool = setup(&g, "watch").await;
    db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
        .await
        .unwrap();
    g.set_enabled("srv".into(), tool, true).await.unwrap();
    let token = CancellationToken::new();
    let revoke = async {
        while !dir.path().join("called").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        db.revoke_item(PREDEFINED_FAST_ID, "srv").await.unwrap();
        db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
            .await
            .unwrap();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            g.invoke(
                PREDEFINED_FAST_ID.into(),
                "srv".into(),
                "echo".into(),
                json!({}),
                &token,
                async |_| true
            ),
            revoke
        )
    })
    .await
    .unwrap();
    assert!(matches!(result, Err(GatewayError::Denied)));
    let log = g.audit(1).await.unwrap();
    assert!(log[0].approved);
    assert_eq!(log[0].state, "revoked");
}

#[tokio::test]
async fn changed_descriptor_never_receives_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = open(&dir).await;
    let tool = setup(&g, "watch").await;
    db.assign_item(PREDEFINED_FAST_ID, "srv", 100)
        .await
        .unwrap();
    g.set_enabled("srv".into(), tool.clone(), true)
        .await
        .unwrap();
    std::fs::write(dir.path().join("changed"), "").unwrap();
    let token = CancellationToken::new();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        g.invoke(
            PREDEFINED_FAST_ID.into(),
            "srv".into(),
            "echo".into(),
            json!({}),
            &token,
            async |_| true,
        ),
    )
    .await
    .unwrap();
    assert!(matches!(result, Err(GatewayError::Denied)));
    assert!(!dir.path().join("called").exists());
    g.refresh("srv".into(), &token).await.unwrap();
    assert!(matches!(
        g.set_enabled("srv".into(), tool, true).await,
        Err(RepositoryError::NotFound)
    ));
}

#[tokio::test]
async fn negotiated_tools_and_call() {
    let dir = tempfile::tempdir().unwrap();
    let client = McpStdio::new(dir.path());
    let token = CancellationToken::new();
    let definition = server("ok");
    let tools = client.list_tools(&definition, &token).await.unwrap();
    assert_eq!(
        tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["echo", "fail"]
    );
    let args = json!({"text":"hola\n\"Boetos\""});
    let result = client
        .call_tool(&definition, "echo", &args, &token)
        .await
        .unwrap();
    assert_eq!(result.text(), args["text"].as_str().unwrap());
    assert!(
        client
            .call_tool(&definition, "fail", &args, &token)
            .await
            .unwrap()
            .is_error
    );
}

/// El servidor falso abre un puerto local, como el que recibe la vuelta del navegador.
#[tokio::test]
async fn a_server_waiting_for_a_sign_in_stays_open_until_the_next_call() {
    let dir = tempfile::tempdir().unwrap();
    let client = McpStdio::new(dir.path());
    let token = CancellationToken::new();
    let mut definition = server("ok");
    let script = dir.path().join("login.cjs");
    std::fs::write(
        &script,
        r#"
        const net=require('net').createServer(s=>s.end()).listen(0,'127.0.0.1');
        require('readline').createInterface({input:process.stdin}).on('line',line=>{
            const {method,id,params}=JSON.parse(line);
            const reply=result=>console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
            if(method==='server/discover')return console.log(JSON.stringify({jsonrpc:'2.0',id,error:{code:-32601,message:'no'}}));
            if(method==='initialize')return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}});
            if(method!=='tools/call')return;
            const port=net.address().port;
            const login='https://ejemplo.com/auth?redirect_uri=http%3A%2F%2Flocalhost%3A'+port;
            reply({isError:true,content:[{type:'text',text:params.name==='login'?port+' '+login:''+port}]});
        }).on('close',()=>process.exit());"#,
    )
    .unwrap();
    definition.args = vec![script.to_str().unwrap().into()];
    let port = async |tool: &str| -> u16 {
        let outcome = client
            .call_tool(&definition, tool, &json!({}), &token)
            .await
            .unwrap();
        outcome.text().split(' ').next().unwrap().parse().unwrap()
    };
    let open = async |port: u16| {
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
    };
    let waiting = port("login").await;
    // Un servidor stdio termina cuando se cierra su entrada: tiene que seguir abierta.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(open(waiting).await, "la persona todavía no terminó");
    let done = port("otra").await;
    assert!(!open(waiting).await, "la llamada siguiente lo reemplaza");
    assert!(
        !open(done).await,
        "sin inicio de sesión se cierra enseguida"
    );
}

#[tokio::test]
async fn rejects_invalid_servers_and_bounds_wait() {
    let dir = tempfile::tempdir().unwrap();
    let client =
        McpStdio::with_timeouts(dir.path(), Duration::from_secs(2), Duration::from_secs(1));
    let token = CancellationToken::new();
    for mode in ["invalid", "oversize", "duplicate", "wrong_id", "version"] {
        assert!(
            matches!(
                client.list_tools(&server(mode), &token).await,
                Err(TransportError::Protocol(_))
            ),
            "{mode}"
        );
    }
    let slow = server("hang");
    assert_eq!(
        client.list_tools(&slow, &token).await,
        Err(TransportError::Timeout)
    );
    let stop = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        token.cancel()
    };
    let (result, ()) = tokio::join!(client.list_tools(&slow, &token), stop);
    assert_eq!(result, Err(TransportError::Cancelled));
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
}

#[cfg(windows)]
#[tokio::test]
async fn cancelling_an_isolated_call_kills_descendants() {
    let (_dir, servers) = data();
    let mut definition = server("ok");
    // El hijo se anota en el temporal propio del servidor y la llamada no contesta nunca.
    let script = r#"
        const cp=require('child_process'),fs=require('fs');
        require('readline').createInterface({input:process.stdin}).on('line',line=>{
            const {method,id,params}=JSON.parse(line);
            const reply=result=>console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
            if(method==='server/discover')return console.log(JSON.stringify({jsonrpc:'2.0',id,error:{code:-32601,message:'no'}}));
            if(method==='initialize')return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}});
            if(method==='notifications/initialized')return;
            const child=cp.spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'inherit',detached:true});
            child.on('error',()=>{});
            fs.writeFileSync(process.env.TEMP+'/child.pid',String(child.pid)+';');
        });
    "#;
    definition.args = vec!["-e".into(), script.replace('\n', " ")];
    isolate(&mut definition, false, Vec::new());
    let token = CancellationToken::new();
    let client = McpStdio::new(&servers);
    let input = json!({});
    let call = client.call_tool(&definition, "hang", &input, &token);
    let cancel_once_spawned = async {
        for _ in 0..100 {
            if let Some(pid) = child_pid(&servers) {
                token.cancel();
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        token.cancel();
        panic!("el servidor no abrió el hijo");
    };
    let (outcome, pid) = tokio::join!(call, cancel_once_spawned);
    assert!(outcome.is_err(), "la llamada cancelada no puede salir bien");
    let mut dead = false;
    for _ in 0..30 {
        if !alive(pid) {
            dead = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    discard(&servers, &definition).await;
    assert!(dead, "el descendiente {pid} sigue vivo");
}

/// Busca el `child.pid` que anotó el servidor, ya escrito entero.
#[cfg(windows)]
fn child_pid(dir: &std::path::Path) -> Option<u32> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            return child_pid(&path);
        }
        if path.file_name()? != "child.pid" {
            return None;
        }
        std::fs::read_to_string(path)
            .ok()?
            .strip_suffix(';')?
            .parse()
            .ok()
    })
}

#[cfg(windows)]
#[tokio::test]
async fn isolated_session_end_kills_descendants() {
    let (_dir, servers) = data();
    let mut definition = server("ok");
    let script = r#"
        const cp=require('child_process');
        require('readline').createInterface({input:process.stdin}).on('line',line=>{
            const {method,id,params}=JSON.parse(line);
            const reply=result=>console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
            if(method==='server/discover')return console.log(JSON.stringify({jsonrpc:'2.0',id,error:{code:-32601,message:'no'}}));
            if(method==='initialize')return reply({protocolVersion:params.protocolVersion,capabilities:{tools:{}}});
            if(method==='notifications/initialized')return;
            try{
                const child=cp.spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'inherit',detached:true});
                child.on('error',()=>{});
                reply({content:[{type:'text',text:String(child.pid)}]});
            }catch(e){reply({isError:true,content:[{type:'text',text:'spawn: '+e.message}]})}
        });
    "#;
    // `inherit` y no `ignore`: este último abre NUL, que no todo Windows permite en un AppContainer.
    definition.args = vec!["-e".into(), script.replace('\n', " ")];
    isolate(&mut definition, false, Vec::new());
    let token = CancellationToken::new();
    let outcome = McpStdio::new(&servers)
        .call_tool(&definition, "spawn", &json!({}), &token)
        .await
        .unwrap();
    let text = outcome.text();
    let pid: u32 = text
        .parse()
        .unwrap_or_else(|_| panic!("el servidor no pudo abrir el hijo: {text}"));
    discard(&servers, &definition).await;
    for _ in 0..30 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("el descendiente {pid} sigue vivo");
}

/// Cambiar el aislamiento retira del disco lo que deja de estar permitido y rige en la próxima llamada.
#[cfg(windows)]
#[tokio::test]
async fn changing_the_isolation_takes_back_the_folders() {
    let (dir, servers) = data();
    let db = Arc::new(SqliteRepository::open(servers.join("t.db")).await.unwrap());
    let gateway = ToolGateway::new(db, McpStdio::new(&servers), models, || 100);
    let id = format!(
        "prueba-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    let item = CatalogItem {
        id: id.clone(),
        name: "Eco".into(),
        kind: CatalogKind::McpServer,
        version: "1".into(),
        read_only: false,
    };
    let sandbox = |folders: Vec<(&std::path::Path, bool)>| {
        Some(McpSandbox {
            network: false,
            folders: folders
                .into_iter()
                .map(|(path, write)| SandboxFolder {
                    path: path.to_string_lossy().into_owned(),
                    write,
                })
                .collect(),
        })
    };
    let notes = dir.path().join("notas");
    std::fs::create_dir_all(&notes).unwrap();
    // Lo que ya está adentro hereda el permiso, y también lo tiene que perder.
    std::fs::create_dir_all(notes.join("sub")).unwrap();
    let inside = [notes.join("a.txt"), notes.join("sub").join("b.txt")];
    for file in &inside {
        std::fs::write(file, "x").unwrap();
    }
    // El script de la prueba está en el repo: el servidor aislado necesita permiso para leerlo.
    let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let copy = dir.path().join("servidor");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::copy(
        scripts.join("mcp_fixture.cjs"),
        copy.join("mcp_fixture.cjs"),
    )
    .unwrap();
    let mut definition = server("ok");
    definition.args[0] = copy.join("mcp_fixture.cjs").to_string_lossy().into_owned();

    // La carpeta de datos no se puede abrir, y nada queda registrado.
    definition.sandbox = sandbox(vec![(&servers, false)]);
    assert!(matches!(
        gateway.register(item.clone(), definition.clone()).await,
        Err(RepositoryError::InvalidInput)
    ));
    definition.sandbox = sandbox(vec![]);
    gateway.register(item, definition).await.unwrap();
    let cancel = CancellationToken::new();
    assert!(
        gateway.refresh(id.clone(), &cancel).await.is_err(),
        "no puede leer su script"
    );

    let both = sandbox(vec![(&copy, false), (&notes, true)]);
    gateway.set_sandbox(id.clone(), both).await.unwrap();
    // Lo permitido queda abierto en el disco en el momento, no cuando el servidor arranca.
    assert_eq!((containers(&copy), containers(&notes)), (1, 1));
    assert_eq!(
        gateway.refresh(id.clone(), &cancel).await.unwrap()[0].name,
        "echo"
    );
    assert!(
        inside.iter().all(|file| containers(file) == 1),
        "los archivos de adentro heredan el permiso"
    );

    gateway
        .set_sandbox(id.clone(), sandbox(vec![(&copy, false)]))
        .await
        .unwrap();
    assert_eq!((containers(&copy), containers(&notes)), (1, 0));
    assert!(
        inside.iter().all(|file| containers(file) == 0),
        "lo heredado también se retira"
    );
    let stored = gateway
        .servers()
        .await
        .unwrap()
        .remove(0)
        .1
        .sandbox
        .unwrap();
    assert_eq!(stored.folders.len(), 1);

    // Pasar a modo de confianza también limpia, y el servidor sigue andando.
    gateway.set_sandbox(id.clone(), None).await.unwrap();
    assert_eq!(containers(&copy), 0);
    assert!(gateway.servers().await.unwrap()[0].1.sandbox.is_none());
    assert!(
        !gateway
            .refresh(id.clone(), &cancel)
            .await
            .unwrap()
            .is_empty()
    );
    gateway.remove(id).await.unwrap();

    // También en el alta: la carpeta queda abierta antes de que el servidor arranque alguna vez.
    let late = format!(
        "prueba-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    let mut fresh = server("ok");
    fresh.sandbox = sandbox(vec![(&notes, false)]);
    gateway
        .register(
            CatalogItem {
                id: late.clone(),
                name: "Tarde".into(),
                kind: CatalogKind::McpServer,
                version: "1".into(),
                read_only: false,
            },
            fresh,
        )
        .await
        .unwrap();
    assert_eq!(containers(&notes), 1, "el alta ya deja abierta la carpeta");
    gateway.remove(late).await.unwrap();
    assert_eq!(containers(&notes), 0);
}

/// Si entre el alta y el arranque una carpeta permitida deja de valer, el servidor aislado no
/// corre: nunca se lo baja a modo de confianza para que arranque igual, y no deja nada creado.
#[cfg(windows)]
#[tokio::test]
async fn an_isolated_server_that_cannot_be_locked_down_does_not_run() {
    let (dir, servers) = data();
    let gone = dir.path().join("borrada");
    std::fs::create_dir_all(&gone).unwrap();
    let mut definition = server("ok");
    isolate(
        &mut definition,
        false,
        vec![SandboxFolder {
            path: allowed_folder(&gone, servers.parent().unwrap())
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            write: false,
        }],
    );
    std::fs::remove_dir(&gone).unwrap();
    let token = CancellationToken::new();
    let result = McpStdio::new(&servers)
        .list_tools(&definition, &token)
        .await;
    assert!(
        matches!(result, Err(TransportError::Spawn(ref text)) if text.contains("carpeta")),
        "{result:?}"
    );
    assert!(
        !servers.join(&definition.item).exists(),
        "no llegó a crear su carpeta"
    );
    // El mismo servidor en modo de confianza sí arranca: lo que lo frena es no poder aplicar el
    // aislamiento, no el programa.
    definition.sandbox = None;
    assert!(
        !McpStdio::new(&servers)
            .list_tools(&definition, &token)
            .await
            .unwrap()
            .is_empty()
    );
}

/// Un ejecutable suelto o un `.cmd` corren aislados abriendo solo su propio archivo, y ese permiso
/// se retira cuando se da de baja el servidor.
#[cfg(windows)]
#[tokio::test]
async fn a_program_file_is_opened_alone_and_closed_with_the_server() {
    let (dir, servers) = data();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let bin = allowed_folder(&bin, servers.parent().unwrap()).unwrap();
    let system = std::path::Path::new(r"C:\Windows\System32\whoami.exe");
    let exe = bin.join("server.exe");
    let script = bin.join("server.cmd");
    std::fs::copy(system, &exe).unwrap();
    std::fs::write(&script, "@echo off\r\nwhoami\r\n").unwrap();
    std::fs::write(bin.join("vecino.txt"), "x").unwrap();
    let cmd = |path: &std::path::Path| {
        [
            "/d".to_owned(),
            "/c".to_owned(),
            path.to_string_lossy().into_owned(),
        ]
    };
    for (mut definition, own) in [
        // Un `.cmd` llega como lo envuelve `resolve_command` del agente.
        (
            McpServerDefinition {
                command: r"C:\Windows\System32\cmd.exe".into(),
                args: cmd(&script).to_vec(),
                ..Default::default()
            },
            &script,
        ),
        (
            McpServerDefinition {
                command: exe.to_string_lossy().into_owned(),
                ..Default::default()
            },
            &exe,
        ),
    ] {
        isolate(&mut definition, false, Vec::new());
        // whoami no habla MCP: sale en seguida. Lo que importa es lo que quedó abierto.
        let tools =
            McpStdio::with_timeouts(&servers, Duration::from_secs(10), Duration::from_secs(5))
                .list_tools(&definition, &CancellationToken::new())
                .await;
        assert!(tools.is_err(), "whoami no es un servidor MCP");
        assert_eq!(
            (containers(own), containers(&bin)),
            (1, 0),
            "solo se abre su propio archivo, nunca la carpeta"
        );
        discard(&servers, &definition).await;
        assert_eq!(containers(own), 0, "el permiso se va con el servidor");
    }
}

/// Instala de verdad un servidor de npm y uno de Python dentro del contenedor. Usa la red y tarda:
/// `cargo test -p boetos-tasks --test mcp_stdio --locked -- --ignored`.
#[cfg(windows)]
#[tokio::test]
#[ignore = "descarga paquetes de npm y PyPI"]
async fn npx_and_uvx_servers_install_and_answer_isolated() {
    let (_dir, servers) = data();
    for (launcher, args, tool, input, expected) in [
        (
            "npx",
            vec!["-y", "@modelcontextprotocol/server-everything"],
            "echo",
            json!({"message": "aislado"}),
            "aislado",
        ),
        (
            "uvx",
            vec!["mcp-server-time"],
            "get_current_time",
            json!({"timezone": "UTC"}),
            "UTC",
        ),
    ] {
        let path = find_program(launcher)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let args = args.into_iter().map(str::to_owned);
        let mut definition = McpServerDefinition::default();
        if path.to_lowercase().ends_with(".exe") {
            definition.command = path;
            definition.args = args.collect();
        } else {
            definition.command = r"C:\Windows\System32\cmd.exe".into();
            definition.args = ["/d".into(), "/c".into(), path]
                .into_iter()
                .chain(args)
                .collect();
        }
        isolate(&mut definition, true, Vec::new());
        let client = McpStdio::new(&servers);
        let token = CancellationToken::new();
        let tools = client.list_tools(&definition, &token).await;
        let outcome = client.call_tool(&definition, tool, &input, &token).await;
        discard(&servers, &definition).await;
        let tools = tools.unwrap_or_else(|error| panic!("{launcher}: {error:?}"));
        assert!(!tools.is_empty(), "{launcher}");
        let text = outcome
            .unwrap_or_else(|error| panic!("{launcher}: {error:?}"))
            .text();
        assert!(text.contains(expected), "{launcher}: {text}");
    }
}
