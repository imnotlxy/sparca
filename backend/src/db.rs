use super::*;
use std::{fs, os::unix::fs::DirBuilderExt, path::Path};

impl App {
    pub fn open(home: &Path) -> anyhow::Result<Self> {
        let mut db = initialize(home)?;
        let tx = db.transaction()?;
        let namespace: String =
            tx.query_row("SELECT id FROM storage_namespace", [], |r| r.get(0))?;
        review::interrupt(&tx)?;
        agents::interrupt(&tx).map_err(|e| anyhow::anyhow!(e.1))?;
        tx.execute_batch("INSERT INTO events(session,run,data) SELECT session,id,json_object('type','finish','status','interrupted') FROM runs WHERE status='running';
                  UPDATE runs SET status='interrupted' WHERE status='running';")?;
        let settings: Value =
            tx.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
        tx.commit()?;
        Ok(Self {
            idle_minutes: tokio::sync::watch::channel(
                settings["idleMinutes"].as_u64().unwrap_or(30),
            )
            .0,
            home: Arc::new(home.canonicalize()?),
            revocations: tokio::sync::watch::channel(()).0,
            changes: tokio::sync::watch::channel(Uuid::nil()).0,
            activity: tokio::sync::watch::channel(Uuid::new_v4()).0,
            running: Default::default(),
            containers: Default::default(),
            dispatch: Default::default(),
            cleanup: Default::default(),
            builds: Default::default(),
            namespace: namespace.into(),
        })
    }
    pub fn connect(&self) -> rusqlite::Result<Connection> {
        connect(&self.home)
    }
    pub async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let app = self.clone();
        tokio::task::spawn_blocking(move || f(&mut app.connect()?))
            .await
            .map_err(Error::internal)?
    }
}

fn connect(home: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(home.join("sparca.sqlite"))?;
    db.execute_batch("PRAGMA foreign_keys=ON")?;
    Ok(db)
}

pub fn initialize(home: &Path) -> anyhow::Result<Connection> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)?;
    let mut db = connect(home)?;
    db.execute_batch("PRAGMA journal_mode=WAL;")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    anyhow::ensure!(version <= 18, "Unsupported database version: {version}");
    if version < 1 {
        tx.execute_batch(
            "CREATE TABLE sessions(id TEXT PRIMARY KEY, data TEXT NOT NULL);
                CREATE TABLE settings(id INTEGER PRIMARY KEY, data TEXT NOT NULL);
                INSERT INTO settings VALUES(1,'{}');
                PRAGMA user_version=1;",
        )?;
    }
    if version < 2 {
        tx.execute_batch("CREATE TABLE runs(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE,status TEXT NOT NULL);
                CREATE INDEX runs_session ON runs(session);
                CREATE UNIQUE INDEX active_run ON runs(session) WHERE status='running';
                CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT,session TEXT NOT NULL,run TEXT NOT NULL REFERENCES runs ON DELETE CASCADE,time INTEGER NOT NULL DEFAULT(unixepoch('subsec')*1000),data TEXT NOT NULL);
                CREATE INDEX timeline ON events(session,seq);
                CREATE INDEX run_events ON events(run,seq);
                PRAGMA user_version=2;")?;
    }
    if version < 3 {
        tx.execute_batch("CREATE TABLE workspaces(name TEXT PRIMARY KEY,session TEXT UNIQUE REFERENCES sessions ON DELETE SET NULL,environment TEXT NOT NULL);
                PRAGMA user_version=3;")?;
    }
    if version < 4 {
        tx.execute_batch(
            "CREATE INDEX usage_time ON events(time) WHERE data->>'type'='usage';
              CREATE INDEX usage_session ON events(session,seq) WHERE data->>'type'='usage';
              PRAGMA user_version=4;",
        )?;
    }
    if version < 5 {
        tx.execute_batch("CREATE TABLE devices(id TEXT PRIMARY KEY,config TEXT NOT NULL,pending INTEGER DEFAULT(unixepoch()));
                PRAGMA user_version=5;")?;
    }
    if version < 6 {
        tx.execute_batch(
            "ALTER TABLE workspaces ADD COLUMN needs_stop INTEGER NOT NULL DEFAULT 1;
                PRAGMA user_version=6;",
        )?;
    }
    if version < 7 {
        tx.execute_batch("CREATE TABLE forges(id TEXT PRIMARY KEY,endpoint TEXT NOT NULL,login TEXT NOT NULL,token TEXT NOT NULL);
                PRAGMA user_version=7;")?;
    }
    if version < 8 {
        tx.execute_batch("CREATE TABLE checkouts(session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE,url TEXT NOT NULL,branch TEXT NOT NULL,path TEXT NOT NULL,PRIMARY KEY(session,url,branch));
                PRAGMA user_version=8;")?;
    }
    if version < 9 {
        secrets::migrate(&tx)?;
    }
    if version < 10 {
        tx.execute_batch("ALTER TABLE checkouts ADD COLUMN base_commit TEXT;
            CREATE TABLE reviews(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE,run TEXT NOT NULL REFERENCES runs ON DELETE CASCADE,data TEXT NOT NULL,status TEXT NOT NULL);
            CREATE INDEX reviews_session ON reviews(session,status);
            CREATE TABLE steering(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions ON DELETE CASCADE,prompt TEXT NOT NULL);
            CREATE INDEX steering_session ON steering(session);
            PRAGMA user_version=10;")?;
    }
    if version < 11 {
        tx.execute_batch(
                "ALTER TABLE workspaces ADD COLUMN idle_since INTEGER;
                UPDATE workspaces SET idle_since=coalesce((SELECT time/1000 FROM events
                    WHERE session=workspaces.session AND data->>'type'='finish' ORDER BY seq DESC LIMIT 1),unixepoch());
                CREATE INDEX workspace_idle ON workspaces(idle_since);
                PRAGMA user_version=11;",
            )?;
    }
    if version < 12 {
        tx.execute_batch(
                "ALTER TABLE sessions ADD COLUMN parent TEXT REFERENCES sessions ON DELETE CASCADE;
                ALTER TABLE sessions ADD COLUMN owner TEXT REFERENCES sessions ON DELETE CASCADE;
                ALTER TABLE sessions ADD COLUMN root TEXT GENERATED ALWAYS AS (coalesce(owner,id)) VIRTUAL;
                CREATE INDEX sessions_root ON sessions(root);
                CREATE INDEX sessions_parent ON sessions(parent);
                DROP VIEW IF EXISTS expired_workspaces;
                DROP TRIGGER IF EXISTS workspace_idle_after_run;
                CREATE VIEW agent_activity AS
                    SELECT s.rowid AS ordinal,s.id,s.parent,s.root,s.data,
                        CASE WHEN r.id IS NOT NULL THEN 'running'
                        WHEN EXISTS(SELECT 1 FROM steering WHERE session=s.id) THEN 'queued'
                        ELSE 'idle' END AS activity
                    FROM sessions s LEFT JOIN runs r ON r.session=s.id AND r.status='running';
                CREATE VIEW active_workspaces AS
                    SELECT s.root FROM runs r JOIN sessions s ON s.id=r.session WHERE r.status='running';
                CREATE VIEW expired_workspaces AS
                    SELECT name,session,environment FROM workspaces,settings
                    WHERE settings.id=1 AND session IS NOT NULL
                    AND idle_since <= unixepoch()-86400*nullif(coalesce(settings.data->>'containerTtlDays',7),0)
                    AND session NOT IN (SELECT root FROM active_workspaces);
                CREATE TRIGGER workspace_idle_after_run AFTER UPDATE OF status ON runs
                    WHEN OLD.status='running' AND NEW.status!='running'
                    BEGIN UPDATE workspaces SET idle_since=unixepoch()
                        WHERE session=(SELECT root FROM sessions WHERE id=NEW.session)
                        AND session NOT IN (SELECT root FROM active_workspaces); END;
                PRAGMA user_version=12;",
            )?;
    }
    if version < 13 {
        tx.execute_batch("CREATE TABLE storage_namespace(id TEXT PRIMARY KEY);
                INSERT INTO storage_namespace VALUES(lower(hex(randomblob(12))));
                CREATE TABLE artifacts(name TEXT PRIMARY KEY, environment TEXT NOT NULL, kind TEXT NOT NULL);
                PRAGMA user_version=13;")?;
    }
    if version < 14 {
        tx.execute_batch("CREATE TABLE pairing_codes(digest BLOB PRIMARY KEY,expires INTEGER NOT NULL);
                CREATE TABLE clients(id TEXT PRIMARY KEY,name TEXT NOT NULL,digest BLOB NOT NULL UNIQUE,created INTEGER NOT NULL DEFAULT(unixepoch()));
                PRAGMA user_version=14;")?;
    }
    if version < 15 {
        tx.execute_batch("CREATE INDEX session_names ON events(seq) WHERE data->>'type'='session_name';
                CREATE INDEX user_models ON events(seq) WHERE data->>'type'='user' AND data->>'steering' IS NOT 1;
                PRAGMA user_version=15;")?;
    }
    if version < 16 {
        let mut settings: Value =
            tx.query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))?;
        if let Some(services) = settings["services"].as_array_mut() {
            for service in services {
                if service["kind"] == "mcp" && !secrets::mcp_endpoint(service) {
                    service["enabled"] = json!(false);
                }
            }
            tx.execute("UPDATE settings SET data=? WHERE id=1", [settings])?;
        }
        tx.pragma_update(None, "user_version", 16)?;
    }
    if version < 17 {
        tx.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS message_ids ON events(data->>'messageId') WHERE data->>'messageId' IS NOT NULL;
            PRAGMA user_version=17;")?;
    }
    if version < 18 {
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS turn_files ON events(run,seq)
            WHERE data->>'type'='user' OR data->'files' IS NOT NULL;
            PRAGMA user_version=18;",
        )?;
    }
    tx.commit()?;
    Ok(db)
}
