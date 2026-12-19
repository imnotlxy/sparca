use super::*;
use axum::{
    Extension,
    http::{HeaderMap, Method, header},
};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

pub fn digest(secret: &str) -> Vec<u8> {
    Sha256::digest(secret).to_vec()
}

pub fn generate(db: &mut Connection) -> rusqlite::Result<String> {
    let code = Uuid::new_v4().simple().to_string();
    let tx = db.transaction()?;
    tx.execute("DELETE FROM pairing_codes WHERE expires<=unixepoch()", [])?;
    tx.execute(
        "INSERT INTO pairing_codes VALUES(?,unixepoch()+300)",
        [digest(&code)],
    )?;
    tx.commit()?;
    Ok(code)
}

pub async fn issue(State(app): State<App>) -> Result<Json<Value>> {
    let code = app.db(|db| Ok(generate(db)?)).await?;
    Ok(Json(json!({"code":code})))
}

fn name(input: &Value) -> Result<String> {
    input["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| Error::invalid("Missing client name"))
}

pub async fn pair(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Response> {
    let name = name(&input)?;
    let code = digest(input["code"].as_str().unwrap_or_default().trim());
    let secret = Uuid::new_v4().simple().to_string();
    let hash = digest(&secret);
    app.db(move |db| {
        let tx = db.transaction()?;
        if tx.execute(
            "DELETE FROM pairing_codes WHERE digest=? AND expires>unixepoch()",
            [code],
        )? == 0
        {
            return Err(Error(
                StatusCode::UNAUTHORIZED,
                "Invalid or expired pairing code".into(),
            ));
        }
        tx.execute(
            "INSERT INTO clients(id,name,digest) VALUES(?,?,?)",
            params![Uuid::new_v4().to_string(), name, hash],
        )?;
        tx.commit()?;
        Ok(())
    })
    .await?;
    let secure = if headers
        .get(header::ORIGIN)
        .is_some_and(|v| v.as_bytes().starts_with(b"https://"))
    {
        "; Secure"
    } else {
        ""
    };
    let cookie =
        format!("sparca={secret}; Path=/api; HttpOnly; SameSite=Strict; Max-Age=34560000{secure}");
    Ok((
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Json(json!({})),
    )
        .into_response())
}

#[derive(Clone)]
pub struct Client {
    id: String,
    changes: tokio::sync::watch::Receiver<()>,
}

impl Client {
    pub async fn revoked(mut self, app: &App) -> Result<()> {
        while self.changes.changed().await.is_ok() {
            let id = self.id.clone();
            if !app
                .db(move |db| {
                    Ok(db
                        .prepare("SELECT 1 FROM clients WHERE id=?")?
                        .exists([id])?)
                })
                .await?
            {
                break;
            }
        }
        Ok(())
    }
}

fn unauthorized() -> Error {
    Error(StatusCode::UNAUTHORIZED, "Pairing required".into())
}

pub async fn authorize(State(app): State<App>, mut req: Request, next: Next) -> Result<Response> {
    let headers = req.headers();
    let secret = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|s| s.trim().strip_prefix("sparca="))
        .ok_or_else(unauthorized)?;
    if req.uri().path() == "/auth" {
        let origin = headers
            .get(header::ORIGIN)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| {
                s.strip_prefix("https://")
                    .or_else(|| s.strip_prefix("http://"))
            });
        if origin.is_none() || origin != headers.get(header::HOST).and_then(|h| h.to_str().ok()) {
            return Err(Error(StatusCode::FORBIDDEN, "Invalid origin".into()));
        }
    } else if !headers.contains_key("x-sparca") {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "Missing X-Sparca header".into(),
        ));
    }
    let changes = app.revocations.subscribe();
    let hash = digest(secret);
    let id = app
        .db(move |db| {
            db.query_row("SELECT id FROM clients WHERE digest=?", [hash], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or_else(unauthorized)
        })
        .await?;
    let client = Client { id, changes };
    req.extensions_mut().insert(client.clone());
    let read = req.method() == Method::GET;
    let mut response = tokio::select! {
        res = next.run(req) => res,
        result = client.revoked(&app), if read => {
            result?;
            return Err(unauthorized());
        }
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    Ok(response)
}

pub async fn list(
    State(app): State<App>,
    Extension(client): Extension<Client>,
) -> Result<Json<Value>> {
    app.db(move |db| {
        let rows = db.prepare("SELECT id,name,created FROM clients ORDER BY rowid DESC")?
            .query_map([], |row| {
                let id: String = row.get(0)?;
                Ok(json!({"id":id,"name":row.get::<_,String>(1)?,"created":row.get::<_,i64>(2)?,"current":id==client.id}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Json(Value::Array(rows)))
    }).await
}

pub async fn rename(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(input): Json<Value>,
) -> Result<Json<Value>> {
    let name = name(&input)?;
    app.db(move |db| {
        if db.execute(
            "UPDATE clients SET name=? WHERE id=?",
            [name, id.to_string()],
        )? == 0
        {
            return Err(Error::missing());
        }
        Ok(Json(json!({})))
    })
    .await
}

async fn revoke(app: App, id: String, current: &str) -> Result<Response> {
    let logout = id == current;
    app.db(move |db| {
        db.execute("DELETE FROM clients WHERE id=?", [id])?;
        Ok(())
    })
    .await?;
    app.revocations.send_replace(());
    let mut response = Json(json!({})).into_response();
    if logout {
        response.headers_mut().insert(
            header::SET_COOKIE,
            "sparca=; Path=/api; HttpOnly; SameSite=Strict; Max-Age=0"
                .parse()
                .unwrap(),
        );
    }
    Ok(response)
}

pub async fn remove(
    State(app): State<App>,
    Extension(client): Extension<Client>,
    Path(id): Path<Uuid>,
) -> Result<Response> {
    revoke(app, id.to_string(), &client.id).await
}

pub async fn logout(
    State(app): State<App>,
    Extension(client): Extension<Client>,
) -> Result<Response> {
    revoke(app, client.id.clone(), &client.id).await
}
