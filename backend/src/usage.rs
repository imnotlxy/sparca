use super::*;
use axum::extract::Query;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Range {
    days: u32,
}

pub async fn insights(State(app): State<App>, Query(range): Query<Range>) -> Result<Json<Value>> {
    let days = range.days;
    if days == 0 {
        return Err(Error::invalid("Invalid date range"));
    }
    app.db(move |db| {
        let start: i64 = db.query_row(
            "SELECT unixepoch('now','start of day')*1000 - (?1-1)*86400000",
            [days],
            |r| r.get(0),
        )?;
        let count: i64 = db.query_row(
            "SELECT count(DISTINCT session) FROM events WHERE time>=? AND data->>'type'='usage'",
            [start],
            |r| r.get(0),
        )?;
        let mut query = db.prepare(
            "WITH usage AS (
                SELECT session, (time-?1)/86400000 day, data->>'provider' provider,
                       data->>'input' + data->>'cacheRead' + data->>'cacheWrite' tokens,
                       data->>'cacheRead' hits, data->>'output' output, data->>'cost' cost
                FROM events WHERE time>=?1 AND data->>'type'='usage'
             ), daily AS (
                SELECT provider,day,count(DISTINCT session) n FROM usage GROUP BY provider,day
             )
             SELECT provider,count(DISTINCT session),sum(tokens),sum(output),
                    round(100.0*sum(hits)/nullif(sum(tokens),0),1),
                    CASE WHEN count(cost)=count(*) THEN sum(cost) END,
                    (SELECT json_group_object(day,n) FROM daily WHERE daily.provider=usage.provider)
             FROM usage GROUP BY provider ORDER BY provider",
        )?;
        let rows = query
            .query_map([start], |r| {
                Ok(json!({
                    "name":r.get::<_,String>(0)?, "count":r.get::<_,i64>(1)?,
                    "input":r.get::<_,i64>(2)?, "output":r.get::<_,i64>(3)?,
                    "cache":r.get::<_,Option<f64>>(4)?, "cost":r.get::<_,Option<f64>>(5)?,
                    "daily":r.get::<_,Value>(6)?
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Json(json!({"count":count,"rows":rows})))
    })
    .await
}

pub async fn metrics(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    app.db(move |db| {
        let value = db.query_row(
            "WITH usage AS (
                SELECT seq,data,data->>'cost' cost FROM events WHERE session=? AND data->>'type'='usage'
             )
             SELECT CASE WHEN count(cost)=count(*) THEN sum(cost) END,
                    (SELECT data->>'context' FROM usage WHERE data->>'purpose' IS NOT 'title' ORDER BY seq DESC LIMIT 1),
                    (SELECT 1000.0*(data->>'output')/nullif(data->>'elapsed',0)
                     FROM usage WHERE data->>'purpose' IS NOT 'title' ORDER BY seq DESC LIMIT 1) FROM usage",
            [id.to_string()], |r| Ok(json!({
                "cost":r.get::<_,Option<f64>>(0)?,
                "context":r.get::<_,Option<f64>>(1)?,
                "tps":r.get::<_,Option<f64>>(2)?
            })))?;
        Ok(Json(value))
    }).await
}
