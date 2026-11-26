pub mod constants;
pub mod error;
pub mod interceptors;
pub mod service;
pub mod utils;

use api::collection::CollectionManager;
use defs::BoxError;
use service::{VectorDBService, run_server};
use std::net::SocketAddr;
use std::sync::Arc;
use utils::ServerEndpoint;

/// Runs the gRPC server on the specified address.
pub async fn run_grpc_server(
    manager: Arc<CollectionManager>,
    addr: SocketAddr,
    keys: Arc<defs::ApiKeyStore>,
    root_password: Option<String>,
    logging: bool,
) -> Result<(), BoxError> {
    let vector_db_service = VectorDBService::new(manager, root_password, logging);
    run_server(vector_db_service, ServerEndpoint::Address(addr), keys)
        .await
        .map_err(|e| -> BoxError { e.to_string().into() })
}

#[cfg(test)]
mod tests;
