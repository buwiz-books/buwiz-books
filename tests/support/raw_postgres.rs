#![allow(dead_code)]
//! A bare PostgreSQL connection for probes that need to hold their own transaction open.

use tokio_postgres::types::{FromSqlOwned, ToSql};
use tokio_postgres::{Client, NoTls};

pub type Error = tokio_postgres::Error;

/// What went wrong, with PostgreSQL's own message. An `Error` alone prints only "db error".
pub fn reason(error: &Error) -> String {
    match std::error::Error::source(error) {
        Some(cause) => format!("{error}: {cause}"),
        None => error.to_string(),
    }
}

pub struct PgConnection(Client);

impl PgConnection {
    pub async fn connect(url: &str) -> Result<Self, Error> {
        let (client, connection) = tokio_postgres::connect(url, NoTls).await?;
        tokio::spawn(connection);
        Ok(Self(client))
    }

    pub async fn batch(&mut self, sql: &str) -> Result<(), Error> {
        self.0.batch_execute(sql).await
    }
}

pub struct Query {
    sql: String,
    params: Vec<Box<dyn ToSql + Sync + Send>>,
}

pub fn query(sql: impl Into<String>) -> Query {
    Query {
        sql: sql.into(),
        params: Vec::new(),
    }
}

impl Query {
    pub fn bind(mut self, value: impl ToSql + Sync + Send + 'static) -> Self {
        self.params.push(Box::new(value));
        self
    }

    fn values(&self) -> Vec<&(dyn ToSql + Sync)> {
        self.params
            .iter()
            .map(|value| &**value as &(dyn ToSql + Sync))
            .collect()
    }

    pub async fn execute(self, connection: &mut PgConnection) -> Result<u64, Error> {
        connection.0.execute(&self.sql, &self.values()).await
    }
}

pub struct Scalar<T>(Query, std::marker::PhantomData<T>);

pub fn query_scalar<T: FromSqlOwned>(sql: impl Into<String>) -> Scalar<T> {
    Scalar(query(sql), std::marker::PhantomData)
}

impl<T: FromSqlOwned> Scalar<T> {
    pub fn bind(self, value: impl ToSql + Sync + Send + 'static) -> Self {
        Self(self.0.bind(value), self.1)
    }

    pub async fn fetch_one(self, connection: &mut PgConnection) -> Result<T, Error> {
        connection.0.query_one(&self.0.sql, &self.0.values()).await?.try_get(0)
    }
}
