use super::*;
use axum::extract::Query;
use reqwest::{Client, Url, redirect::Policy};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Credentials {
    endpoint: String,
    token: String,
}

pub struct Forge {
    base: String,
    client: Client,
    github: bool,
    token: String,
}

pub fn token(db: &Connection, id: &str, endpoint: &str, login: &str) -> Result<String> {
    Ok(db.query_row(
        "SELECT token FROM forges WHERE id=? AND endpoint=? AND login=?",
        params![id, endpoint, login],
        |r| r.get(0),
    )?)
}

impl Forge {
    pub fn git(&self, request: reqwest::RequestBuilder, login: &str) -> reqwest::RequestBuilder {
        request.basic_auth(login, Some(&self.token))
    }
    fn new(id: &str, credentials: Credentials) -> Result<Self> {
        let endpoint = credentials.endpoint.trim_end_matches('/');
        let url = Url::parse(endpoint).map_err(|_| Error::invalid("Invalid URL"))?;
        let github = id == "github";
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || credentials.token.is_empty()
            || (github && endpoint != "https://github.com")
        {
            return Err(Error::invalid("Expected an HTTPS instance URL and token"));
        }
        let client = Client::builder()
            .user_agent("Sparca")
            .redirect(Policy::none())
            .build()
            .map_err(Error::internal)?;
        Ok(Self {
            client,
            github,
            base: if github {
                "https://api.github.com".to_owned()
            } else {
                format!("{endpoint}/api/v1")
            },
            token: credentials.token,
        })
    }

    pub fn load(db: &Connection, id: &str, endpoint: &str, login: &str) -> Result<Self> {
        let token = token(db, id, endpoint, login)?;
        Self::new(
            id,
            Credentials {
                endpoint: endpoint.into(),
                token,
            },
        )
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request(path, None).await
    }

    pub async fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let auth = if self.github { "Bearer" } else { "token" };
        let url = format!("{}{path}", self.base);
        let req = match body {
            Some(body) => self.client.post(url).json(&body),
            None => self.client.get(url),
        };
        let response = req
            .header("Authorization", format!("{auth} {}", self.token))
            .send()
            .await
            .map_err(|_| {
                Error::invalid("Cannot connect to Git platform. Check the URL and TLS certificate.")
            })?;
        if !response.status().is_success() {
            return Err(Error::invalid(&format!(
                "Git platform: {}",
                response.status()
            )));
        }
        response
            .json()
            .await
            .map_err(|_| Error::invalid("Invalid Git API response"))
    }

    async fn pages(&self, path: &str) -> Result<Vec<Value>> {
        let limit = if self.github { "per_page" } else { "limit" };
        let mut rows = vec![];
        for page in 1.. {
            let batch = self.get(&format!("{path}?{limit}=50&page={page}")).await?;
            let batch = batch
                .as_array()
                .ok_or_else(|| Error::invalid("Invalid Git API list"))?;
            rows.extend_from_slice(batch);
            if batch.len() < 50 {
                break;
            }
        }
        Ok(rows)
    }
}

pub async fn connect(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<Credentials>,
) -> Result<Json<Value>> {
    let endpoint = input.endpoint.trim_end_matches('/').to_owned();
    let forge = Forge::new(&id, input)?;
    let profile = forge.get("/user").await?;
    let login = profile["login"]
        .as_str()
        .ok_or_else(|| Error::invalid("Missing account name"))?
        .to_owned();
    app.db(move |db| {
        db.execute(
            "INSERT OR REPLACE INTO forges VALUES(?,?,?,?)",
            params![id, endpoint, login, forge.token],
        )?;
        Ok(Json(json!({"login":login})))
    })
    .await
}

pub async fn revoke(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Value>> {
    app.db(move |db| {
        db.execute("DELETE FROM forges WHERE id=?", [id])?;
        Ok(Json(json!({})))
    })
    .await
}

#[derive(Deserialize)]
pub struct Filter {
    repo: Option<String>,
}

pub async fn list(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(filter): Query<Filter>,
) -> Result<Json<Value>> {
    let (credentials, login) = app
        .db({
            let id = id.clone();
            move |db| {
                Ok(db.query_row(
                    "SELECT endpoint,token,login FROM forges WHERE id=?",
                    [id],
                    |r| {
                        Ok((
                            Credentials {
                                endpoint: r.get(0)?,
                                token: r.get(1)?,
                            },
                            r.get::<_, String>(2)?,
                        ))
                    },
                )?)
            }
        })
        .await?;
    let endpoint = credentials.endpoint.clone();
    let forge = Forge::new(&id, credentials)?;
    let mut rows = vec![];
    if let Some(repo) = filter.repo {
        validate_repo(&repo)?;
        for b in forge.pages(&format!("/repos/{repo}/branches")).await? {
            rows.push(json!({"name":b["name"],"commit":b["commit"]["sha"].as_str().or(b["commit"]["id"].as_str())}))
        }
    } else {
        for r in forge.pages("/user/repos").await? {
            rows.push(json!({"name":r["full_name"],"branch":r["default_branch"]}))
        }
    }
    Ok(Json(json!({"login":login,"endpoint":endpoint,"rows":rows})))
}

pub fn valid_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn validate_repo(repo: &str) -> Result<()> {
    if repo.split('/').count() != 2 || !repo.split('/').all(valid_segment) {
        return Err(Error::invalid("Invalid repository name"));
    }
    Ok(())
}
