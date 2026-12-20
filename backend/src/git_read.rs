use super::*;
use axum::body::Body;
use std::collections::BTreeSet;

mod relay;
pub use relay::Relay;
#[cfg(test)]
mod tests;

pub fn validate(data: &Value) -> Result<()> {
    if let Some(scope) = data.get("gitRead")
        && scope != "all"
        && scope != "attached"
    {
        return Err(Error::invalid("Invalid Git read scope"));
    }
    Ok(())
}

pub fn all(env: &Value, settings: &Value) -> bool {
    env.get("gitRead").unwrap_or(&settings["gitRead"]) == "all"
}

pub fn settings(db: &Connection) -> Result<Value> {
    Ok(db.query_row(
        "SELECT json_object('gitRead',data->>'gitRead','services',
            json((SELECT json_group_array(json(value)) FROM json_each(data,'$.services') WHERE value->>'kind'='forge')))
         FROM settings WHERE id=1", [], |row|row.get(0))?)
}

fn forges(settings: &Value) -> impl Iterator<Item = &Value> {
    settings["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["kind"] == "forge")
}

fn roots(env: &Value, settings: &Value) -> BTreeSet<String> {
    let mut roots = BTreeSet::from(["https://github.com".to_owned()]);
    for service in forges(settings) {
        if let Some(endpoint) = service["endpoint"].as_str()
            && let Ok(url) = reqwest::Url::parse(endpoint)
            && url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
        {
            roots.insert(url.as_str().trim_end_matches('/').to_owned());
        }
    }
    for repo in env["repositories"].as_array().into_iter().flatten() {
        if let Some(url) = repo["url"].as_str()
            && let Ok(url) = reqwest::Url::parse(url)
        {
            roots.insert(url.origin().ascii_serialization());
        }
    }
    roots
}

fn canonical(url: &str) -> &str {
    let url = url.trim_end_matches('/');
    url.strip_suffix(".git").unwrap_or(url)
}

fn attachment<'a>(env: &'a Value, url: &str) -> Option<&'a Value> {
    env["repositories"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["url"].as_str().is_some_and(|s| canonical(s) == url))
}

pub fn check_trial(draft: &Value, settings: &Value, repos: &Value) -> Result<()> {
    if !all(draft, settings) {
        for repo in repos.as_array().into_iter().flatten() {
            if repo["forge"].is_string()
                && attachment(draft, canonical(repo["url"].as_str().unwrap())).is_none()
            {
                return Err(Error::invalid(
                    "Private Git access requires an attached repository",
                ));
            }
        }
    }
    Ok(())
}

struct Target<'a> {
    url: String,
    forge: Option<&'a Value>,
}

fn target<'a>(env: &Value, settings: &'a Value, path: &str, method: &str) -> Option<Target<'a>> {
    let suffix = match method {
        "GET" => "/info/refs?service=git-upload-pack",
        "POST" => "/git-upload-pack",
        _ => return None,
    };
    let raw = path.strip_suffix(suffix)?;
    let repo = format!("https://{}", raw.strip_suffix(".git").unwrap_or(raw));
    let roots = roots(env, settings);
    let (root, name) = roots
        .iter()
        .rev()
        .find_map(|root| Some((root, repo.strip_prefix(root)?.strip_prefix('/')?)))?;
    if !name.split('/').all(forge::valid_segment) {
        return None;
    }
    let mounted = attachment(env, &repo);
    let standard = name.split('/').count() == 2;
    if !standard && mounted.is_none() {
        return None;
    }
    let forge = if standard && (all(env, settings) || mounted.is_some()) {
        forges(settings)
            .filter(|s| {
                s["login"].is_string()
                    && s["id"].is_string()
                    && s["endpoint"]
                        .as_str()
                        .is_some_and(|s| s.trim_end_matches('/') == root)
            })
            .max_by_key(|s| mounted.is_some_and(|r| r["forge"] == s["id"]))
    } else {
        None
    };
    Some(Target {
        url: format!("{repo}.git{suffix}"),
        forge,
    })
}

#[derive(Clone)]
struct Access {
    app: App,
    env: Arc<Value>,
    client: reqwest::Client,
}

impl Access {
    async fn read(&self, req: hyper::Request<hyper::body::Incoming>) -> Result<Response> {
        let path = req
            .uri()
            .path_and_query()
            .ok_or_else(Error::missing)?
            .as_str()
            .strip_prefix('/')
            .ok_or_else(Error::missing)?
            .to_owned();
        let method = req.method().clone();
        let env = self.env.clone();
        let (url, auth) = self
            .app
            .db(move |db| {
                let settings = settings(db)?;
                let target = target(&env, &settings, &path, method.as_str()).ok_or_else(|| {
                    Error(StatusCode::FORBIDDEN, "Only Git reads are allowed".into())
                })?;
                let auth = if let Some(service) = target.forge {
                    let id = service["id"].as_str().unwrap();
                    let login = service["login"].as_str().unwrap();
                    let endpoint = service["endpoint"].as_str().unwrap().trim_end_matches('/');
                    Some((forge::token(db, id, endpoint, login)?, login.to_owned()))
                } else {
                    None
                };
                Ok((target.url, auth))
            })
            .await?;
        let mut request = self.client.request(req.method().clone(), url);
        if let Some((token, login)) = auth {
            request = request.basic_auth(login, Some(token));
        }
        if let Some(version) = req.headers().get("git-protocol") {
            request = request.header("Git-Protocol", version);
        }
        let kind = if req.method() == "POST" {
            request = request.header("Content-Type", "application/x-git-upload-pack-request");
            for name in ["content-encoding", "content-length"] {
                if let Some(value) = req.headers().get(name) {
                    request = request.header(name, value);
                }
            }
            request = request.body(reqwest::Body::wrap(req.into_body()));
            "application/x-git-upload-pack-result"
        } else {
            "application/x-git-upload-pack-advertisement"
        };
        let response = request
            .header("Accept", kind)
            .send()
            .await
            .map_err(|e| Error(StatusCode::BAD_GATEWAY, e.to_string()))?;
        if response.status().is_client_error() || response.status().is_server_error() {
            return Err(Error(
                response.status(),
                "Repository unavailable or access denied".into(),
            ));
        }
        if !response.status().is_success()
            || response
                .headers()
                .get("content-type")
                .is_none_or(|h| h != kind)
        {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                "Invalid Git response".into(),
            ));
        }
        Ok((
            [("content-type", kind)],
            Body::from_stream(response.bytes_stream()),
        )
            .into_response())
    }
}
