use boetos_tasks::*;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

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
async fn isolated_process_denies_user_files_writes_and_loopback() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("private.txt");
    std::fs::write(&secret, "original").unwrap();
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
            const {file,port}=params.arguments;
            const r=[attempt(()=>fs.readFileSync(file)),attempt(()=>fs.writeFileSync(file,'changed')),
                attempt(()=>fs.writeFileSync('local.txt','changed')),attempt(()=>fs.readFileSync(process.execPath))];
            const end=status=>reply({content:[{type:'text',text:JSON.stringify([...r,status])}]});
            net.connect(port,'127.0.0.1',()=>end('allowed')).once('error',e=>end(e.code));
        });
    "#;
    definition.args = vec!["-e".into(), script.replace('\n', " ")];
    let token = CancellationToken::new();
    let outcome = McpStdio::isolated(dir.path())
        .call_tool(
            &definition,
            "probe",
            &json!({"file":secret,"port":port}),
            &token,
        )
        .await
        .unwrap();
    let report: Vec<String> = serde_json::from_str(&outcome.text()).unwrap();
    assert_eq!(report.len(), 5);
    assert!(
        report[..3].iter().all(|r| r == "EPERM" || r == "EACCES"),
        "{report:?}"
    );
    assert_eq!(report[3], "allowed");
    assert_ne!(report[4], "allowed");
    assert_eq!(std::fs::read_to_string(secret).unwrap(), "original");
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
async fn isolated_session_end_kills_descendants() {
    let dir = tempfile::tempdir().unwrap();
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
    let token = CancellationToken::new();
    let outcome = McpStdio::isolated(dir.path())
        .call_tool(&definition, "spawn", &json!({}), &token)
        .await
        .unwrap();
    let text = outcome.text();
    let pid: u32 = text
        .parse()
        .unwrap_or_else(|_| panic!("el servidor no pudo abrir el hijo: {text}"));
    for _ in 0..30 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("el descendiente {pid} sigue vivo");
}
