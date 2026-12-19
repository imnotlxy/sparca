use super::*;
use axum::body::Body;
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
};

#[derive(Serialize, Deserialize)]
pub struct File {
    pub id: Uuid,
    pub name: String,
}

pub fn directory(app: &App, id: Uuid) -> PathBuf {
    app.home.join("files").join(id.to_string())
}

pub async fn validate(app: &App, id: Uuid, files: &[File]) -> Result<()> {
    for file in files {
        if file.name.is_empty()
            || file.name == "."
            || file.name == ".."
            || file.name.contains(['/', '\\'])
            || file.name.chars().any(char::is_control)
            || file.name.len() > 255
        {
            return Err(Error::invalid("Invalid filename"));
        }
        let path = directory(app, id).join(file.id.to_string());
        fs::metadata(path).await.map_err(|_| Error::missing())?;
    }
    Ok(())
}

pub async fn upload(
    State(app): State<App>,
    Path((id, file)): Path<(Uuid, Uuid)>,
    mut body: Body,
) -> Result<Json<Value>> {
    app.db(move |db| {
        db.query_row(
            "SELECT id FROM sessions WHERE id=?",
            [id.to_string()],
            |_| Ok(()),
        )?;
        Ok(())
    })
    .await?;
    let dir = directory(&app, id);
    fs::create_dir_all(&dir).await.map_err(Error::internal)?;
    let path = dir.join(file.to_string());
    let (handle, tmp) = tempfile::NamedTempFile::new_in(dir)
        .map_err(Error::internal)?
        .into_parts();
    let mut output = fs::File::from_std(handle);
    while let Some(frame) = body.frame().await {
        if let Ok(bytes) = frame.map_err(Error::internal)?.into_data() {
            output.write_all(&bytes).await.map_err(Error::internal)?;
        }
    }
    output.flush().await.map_err(Error::internal)?;
    if let Err(e) = fs::hard_link(&tmp, &path).await {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(Error::internal(e));
        }
        if !same_contents(&tmp, &path).await.map_err(Error::internal)? {
            return Err(Error::conflict());
        }
    }
    Ok(Json(json!({"id":file})))
}

async fn same_contents(a: &std::path::Path, b: &std::path::Path) -> std::io::Result<bool> {
    let mut a = fs::File::open(a).await?;
    let mut b = fs::File::open(b).await?;
    if a.metadata().await?.len() != b.metadata().await?.len() {
        return Ok(false);
    }
    let mut left = vec![0; 65536];
    let mut right = vec![0; left.len()];
    loop {
        let n = a.read(&mut left).await?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..n]).await?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

pub async fn download(
    State(app): State<App>,
    Path((id, file)): Path<(Uuid, Uuid)>,
    req: Request,
) -> Result<Response> {
    let mut response =
        tower_http::services::ServeFile::new(directory(&app, id).join(file.to_string()))
            .try_call(req)
            .await
            .map_err(Error::internal)?
            .into_response();
    response
        .headers_mut()
        .insert("content-disposition", "attachment".parse().unwrap());
    response
        .headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    Ok(response)
}

pub async fn remove(app: &App, id: Uuid) -> Result<()> {
    match fs::remove_dir_all(directory(app, id)).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::internal(e)),
    }
}
