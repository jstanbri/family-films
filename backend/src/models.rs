use chrono::{NaiveDate, DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ── Person ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Person {
    pub id: Uuid,
    pub name: String,
    pub relationship: Option<String>,
    pub date_of_birth: Option<NaiveDate>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreatePerson {
    pub name: String,
    pub relationship: Option<String>,
    pub date_of_birth: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdatePerson {
    pub name: String,
    pub relationship: Option<String>,
    pub date_of_birth: Option<String>,
    pub notes: Option<String>,
}

// ── Video ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Video {
    pub id: Uuid,
    pub title: String,
    pub filename: String,
    pub date_filmed: Option<NaiveDate>,
    pub place: Option<String>,
    pub description: Option<String>,
    pub reel_number: Option<String>,
    pub digitised_by: Option<String>,
    pub duration_secs: Option<i32>,
    pub file_size: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}


#[derive(Debug, Serialize, Deserialize)]
pub struct SearchParams {
    #[serde(default, deserialize_with = "blank_is_none")]
    pub q: Option<String>,
    #[serde(default, deserialize_with = "blank_is_none")]
    pub person_id: Option<Uuid>,
    #[serde(default, deserialize_with = "blank_is_none")]
    pub place: Option<String>,
    #[serde(default, deserialize_with = "blank_is_none")]
    pub year: Option<i32>,
}

/// HTML forms send empty fields as `name=`; treat those as "not set".
fn blank_is_none<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match Option::<String>::deserialize(d)?.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(v) => v.parse().map(Some).map_err(serde::de::Error::custom),
    }
}

#[cfg(test)]
mod tests {
    use super::SearchParams;
    use axum::extract::Query;

    fn parse(qs: &str) -> Result<SearchParams, String> {
        Query::<SearchParams>::try_from_uri(&format!("/videos/search?{qs}").parse().unwrap())
            .map(|q| q.0)
            .map_err(|e| e.to_string())
    }

    #[test]
    fn blank_filters_are_unset() {
        // what the Films page sends when only the search box has been typed in
        let p = parse("q=wedding&person_id=&year=").unwrap();
        assert_eq!(p.q.as_deref(), Some("wedding"));
        assert!(p.person_id.is_none() && p.year.is_none());
        // and when it has been cleared again
        let p = parse("q=&person_id=&year=").unwrap();
        assert!(p.q.is_none());
        assert!(parse("").unwrap().q.is_none());
    }

    #[test]
    fn real_values_still_parse_and_junk_is_rejected() {
        let p = parse("year=1965&person_id=6f0b7d66-8a2f-4b8e-9d2a-1d0f2d3c4b5a").unwrap();
        assert_eq!(p.year, Some(1965));
        assert!(p.person_id.is_some());
        assert!(parse("year=abc").is_err());
        assert!(parse("person_id=nope").is_err());
    }
}