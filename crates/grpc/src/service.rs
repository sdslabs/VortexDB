use std::str::FromStr;
use std::sync::Arc;

use crate::error::GrpcError;
use crate::interceptors;
use crate::service::vectordb::{ContentType, Uuid};
use crate::utils::log_rpc;
use crate::{
    constants::{ROOT_PASSWORD_HEADER_KEY, SIMILARITY_PROTOBUFF_MAP},
    utils::ServerEndpoint,
};
use api::collection::CollectionManager;
use defs::SearchQueryInput;
use tonic::{Request, Response, Status, service::InterceptorLayer, transport::Server};
use tracing::{Level, event};
use uuid::Uuid as UuidCrate;
use vectordb::{
    CollectionId, CollectionInfo, DenseVector, InsertVectorRequest, InsertVectorsBatchRequest,
    InsertVectorsBatchResponse, ListCollectionsRequest, ListCollectionsResponse, Point, PointId,
    PointReference, SearchPointsBatchRequest, SearchPointsBatchResponse, SearchRequest,
    SearchResponse,
    vector_db_server::{VectorDb, VectorDbServer},
};

pub mod vectordb {
    tonic::include_proto!("vectordb");
}

pub struct VectorDBService {
    pub manager: Arc<CollectionManager>,
    pub root_password: Option<String>,
    pub logging: bool,
}

impl VectorDBService {
    pub fn new(
        manager: Arc<CollectionManager>,
        root_password: Option<String>,
        logging: bool,
    ) -> Self {
        Self {
            manager,
            root_password,
            logging,
        }
    }

    fn collection(&self, name: &str) -> Result<Arc<api::VectorDb>, Status> {
        self.manager
            .get(name)
            .map_err(|e| Status::from(GrpcError::from(e)))
    }

    fn require_root_password<T>(&self, request: &Request<T>) -> Result<(), Status> {
        let expected = self.root_password.as_deref().ok_or_else(|| {
            Status::failed_precondition(
                "collection lifecycle RPCs are disabled: VORTEXDB_ROOT_PASSWORD is not set",
            )
        })?;

        let presented = request
            .metadata()
            .get(ROOT_PASSWORD_HEADER_KEY)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();

        if defs::constant_time_eq(expected.as_bytes(), presented.as_bytes()) {
            Ok(())
        } else {
            Err(Status::permission_denied("invalid root password"))
        }
    }
}

fn parse_point_id(value: &str) -> Result<UuidCrate, Status> {
    UuidCrate::from_str(value)
        .map_err(|_| Status::invalid_argument(format!("invalid point id: '{value}'")))
}

/// map the protobuf index-type enum onto the domain enum
fn index_type_from_proto(value: i32) -> Result<index::IndexType, Status> {
    match vectordb::IndexType::try_from(value) {
        Ok(vectordb::IndexType::Flat) => Ok(index::IndexType::Flat),
        Ok(vectordb::IndexType::KdTree) => Ok(index::IndexType::KDTree),
        Ok(vectordb::IndexType::Hnsw) => Ok(index::IndexType::HNSW),
        Err(_) => Err(Status::invalid_argument(format!(
            "invalid index_type: {value}"
        ))),
    }
}

fn similarity_to_proto(similarity: defs::Similarity) -> i32 {
    match similarity {
        defs::Similarity::Euclidean => vectordb::Similarity::Euclidean as i32,
        defs::Similarity::Manhattan => vectordb::Similarity::Manhattan as i32,
        defs::Similarity::Hamming => vectordb::Similarity::Hamming as i32,
        defs::Similarity::Cosine => vectordb::Similarity::Cosine as i32,
    }
}

fn index_type_to_proto(index_type: index::IndexType) -> i32 {
    match index_type {
        index::IndexType::Flat => vectordb::IndexType::Flat as i32,
        index::IndexType::KDTree => vectordb::IndexType::KdTree as i32,
        index::IndexType::HNSW => vectordb::IndexType::Hnsw as i32,
    }
}

fn collection_info(spec: api::collection::CollectionSpec) -> CollectionInfo {
    CollectionInfo {
        collection_id: Some(CollectionId { id: spec.id }),
        dimension: spec.dimension as u64,
        similarity: similarity_to_proto(spec.similarity),
        index_type: index_type_to_proto(spec.index_type),
    }
}

#[tonic::async_trait]
impl VectorDb for VectorDBService {
    async fn insert_vector(
        &self,
        request: Request<InsertVectorRequest>,
    ) -> Result<Response<PointId>, Status> {
        log_rpc("insert_vector", self.logging);
        interceptors::require_write_role(&request)?;

        let inner_request = request.into_inner();

        let dense_vector = inner_request.vector;
        if dense_vector.is_none() {
            return Err(Status::invalid_argument("dense_vector is empty"));
        }

        // TODO: Implement payload handling once its defined
        // fetch payload and default to empty struct otherwise

        let payload = inner_request.payload.unwrap_or_default();
        let payload_content = payload.content;
        let payload_type =
            match ContentType::try_from(payload.content_type).unwrap_or(ContentType::Text) {
                ContentType::Text => defs::ContentType::Text,
                ContentType::Image => defs::ContentType::Image,
            };

        let c_id = inner_request
            .collection_id
            .map(|c| c.id)
            .unwrap_or_default();

        let db = self.collection(&c_id)?;

        let point_id = db.insert(
            dense_vector.unwrap().values,
            defs::Payload {
                content_type: payload_type,
                content: payload_content,
            },
        );

        let res = point_id.map_err(|e| Status::from(crate::error::GrpcError::from(e)))?;

        Ok(Response::new(PointId {
            id: Some(Uuid {
                value: res.to_string(),
            }),
        }))
    }

    async fn get_point(&self, request: Request<PointReference>) -> Result<Response<Point>, Status> {
        log_rpc("get_point", self.logging);

        let inner_request = request.into_inner();

        let point_id = inner_request
            .id
            .unwrap_or_default()
            .id
            .unwrap_or_default()
            .value;

        let c_id = inner_request
            .collection_id
            .map(|c| c.id)
            .unwrap_or_default();

        let db = self.collection(&c_id)?;

        let point_uuid = parse_point_id(&point_id)?;

        let point_opt = db
            .get(point_uuid)
            .map_err(|e| Status::from(crate::error::GrpcError::from(e)))?;

        // return error if not found
        let point = point_opt.ok_or(Status::not_found(format!("point not found: {}", point_id)))?;

        let payload = point.payload.map(|p| vectordb::Payload {
            content_type: match p.content_type {
                defs::ContentType::Text => ContentType::Text as i32,
                defs::ContentType::Image => ContentType::Image as i32,
            },
            content: p.content,
        });

        Ok(Response::new(Point {
            id: Some(PointId {
                id: Some(Uuid {
                    value: point.id.to_string(),
                }),
            }),
            vector: Some(DenseVector {
                values: point.vector.unwrap_or_default(),
            }),
            payload,
        }))
    }

    async fn search_points(
        &self,
        request: Request<SearchRequest>,
    ) -> Result<Response<SearchResponse>, Status> {
        log_rpc("search_points", self.logging);

        let search_request = request.into_inner();

        // extract request arguments
        let query_vect = search_request
            .query_vector
            .ok_or(Status::invalid_argument("Invalid query_vector"))?;
        let similarity = SIMILARITY_PROTOBUFF_MAP
            .get(search_request.similarity as usize)
            .ok_or(Status::invalid_argument("Invalid similarity"))?;
        let limit = search_request.limit;

        if limit == 0 {
            return Err(Status::invalid_argument("Limit must be greater than zero"));
        }

        let c_id = search_request
            .collection_id
            .map(|c| c.id)
            .unwrap_or_default();

        let db = self.collection(&c_id)?;

        let result_point_ids = db
            .search(SearchQueryInput {
                vector: query_vect.values,
                similarity: *similarity,
                limit: limit as usize,
                ef: (search_request.ef > 0).then_some(search_request.ef as usize),
            })
            .map_err(|e| Status::from(crate::error::GrpcError::from(e)))?;

        // create a mapped vector of PointIds
        let (result, scores) = result_point_ids
            .into_iter()
            .map(|(id, score)| {
                (
                    PointId {
                        id: Some(Uuid {
                            value: id.to_string(),
                        }),
                    },
                    score,
                )
            })
            .unzip();

        Ok(Response::new(SearchResponse {
            result_point_ids: result,
            scores,
        }))
    }

    async fn delete_point(&self, request: Request<PointReference>) -> Result<Response<()>, Status> {
        log_rpc("delete_point", self.logging);
        interceptors::require_write_role(&request)?;

        let delete_request = request.into_inner();

        let point_id = delete_request
            .id
            .unwrap_or_default()
            .id
            .unwrap_or_default()
            .value;

        let c_id = delete_request
            .collection_id
            .map(|c| c.id)
            .unwrap_or_default();

        let db = self.collection(&c_id)?;

        let point_uuid = parse_point_id(&point_id)?;

        match db.delete(point_uuid) {
            Ok(found) => {
                if found {
                    Ok(Response::new(()))
                } else {
                    Err(Status::not_found("Point not found"))
                }
            }
            Err(e) => Err(Status::from(crate::error::GrpcError::from(e))),
        }
    }

    async fn insert_vectors_batch(
        &self,
        request: tonic::Request<InsertVectorsBatchRequest>,
    ) -> Result<tonic::Response<InsertVectorsBatchResponse>, tonic::Status> {
        interceptors::require_write_role(&request)?;
        let req = request.into_inner();
        let mut ids = Vec::with_capacity(req.vectors.len());

        // Extract CollectionID for each vector and check if all are same or not

        for vec in req.vectors {
            let payload = vec.payload.map(|p| defs::Payload {
                content_type: match ContentType::try_from(p.content_type)
                    .unwrap_or(ContentType::Text)
                {
                    ContentType::Text => defs::ContentType::Text,
                    ContentType::Image => defs::ContentType::Image,
                },
                content: p.content,
            });

            let c_id = vec.collection_id.map(|c| c.id).unwrap_or_default();

            let db = self.collection(&c_id)?;

            let id = db
                .insert(
                    vec.vector.unwrap_or_default().values,
                    payload.unwrap_or_default(),
                )
                .map_err(|e| tonic::Status::internal(e.to_string()))?;

            ids.push(PointId {
                id: Some(Uuid {
                    value: id.to_string(),
                }),
            });
        }

        Ok(tonic::Response::new(InsertVectorsBatchResponse { ids }))
    }

    async fn search_points_batch(
        &self,
        request: tonic::Request<SearchPointsBatchRequest>,
    ) -> Result<tonic::Response<SearchPointsBatchResponse>, tonic::Status> {
        let req = request.into_inner();
        let mut results = Vec::with_capacity(req.queries.len());

        for query in req.queries {
            let similarity = SIMILARITY_PROTOBUFF_MAP
                .get(query.similarity as usize)
                .ok_or(tonic::Status::invalid_argument("Invalid similarity"))?;

            let c_id = query.collection_id.map(|c| c.id).unwrap_or_default();

            let db = self.collection(&c_id)?;

            let ids = db
                .search(SearchQueryInput {
                    vector: query
                        .query_vector
                        .ok_or(tonic::Status::invalid_argument("missing query_vector"))?
                        .values,
                    similarity: *similarity,
                    limit: query.limit as usize,
                    ef: (query.ef > 0).then_some(query.ef as usize),
                })
                .map_err(|e| tonic::Status::from(GrpcError::from(e)))?;

            let (result_point_ids, scores) = ids
                .into_iter()
                .map(|(id, score)| {
                    (
                        PointId {
                            id: Some(Uuid {
                                value: id.to_string(),
                            }),
                        },
                        score,
                    )
                })
                .unzip();
            results.push(SearchResponse {
                result_point_ids,
                scores,
            });
        }

        Ok(tonic::Response::new(SearchPointsBatchResponse { results }))
    }

    async fn create_collection(
        &self,
        request: Request<CollectionInfo>,
    ) -> Result<Response<CollectionInfo>, Status> {
        log_rpc("create_collection", self.logging);
        interceptors::require_write_role(&request)?;
        self.require_root_password(&request)?;

        let info = request.into_inner();

        let name = info.collection_id.map(|c| c.id).unwrap_or_default();

        let similarity = *SIMILARITY_PROTOBUFF_MAP
            .get(info.similarity as usize)
            .ok_or(Status::invalid_argument("Invalid similarity"))?;

        let index_type = index_type_from_proto(info.index_type)?;

        let spec = api::collection::CollectionSpec {
            id: name.clone(),
            dimension: info.dimension as usize,
            similarity,
            index_type,
        };

        self.manager
            .create(spec)
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(CollectionInfo {
            collection_id: Some(CollectionId { id: name }),
            dimension: info.dimension,
            similarity: info.similarity,
            index_type: info.index_type,
        }))
    }

    async fn get_collection(
        &self,
        request: Request<CollectionId>,
    ) -> Result<Response<CollectionInfo>, Status> {
        log_rpc("get_collection", self.logging);

        let name = request.into_inner().id;

        let spec = self
            .manager
            .describe(&name)
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(collection_info(spec)))
    }

    async fn list_collections(
        &self,
        _request: Request<ListCollectionsRequest>,
    ) -> Result<Response<ListCollectionsResponse>, Status> {
        log_rpc("list_collections", self.logging);

        let specs = self
            .manager
            .list()
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(ListCollectionsResponse {
            collections: specs.into_iter().map(collection_info).collect(),
        }))
    }

    async fn delete_collection(
        &self,
        request: Request<CollectionId>,
    ) -> Result<Response<()>, Status> {
        log_rpc("delete_collection", self.logging);
        interceptors::require_write_role(&request)?;
        self.require_root_password(&request)?;

        let name = request.into_inner().id;

        self.manager
            .delete(&name)
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(()))
    }
}

pub async fn run_server(
    vector_db_service: VectorDBService,
    endpoint: ServerEndpoint,
    keys: Arc<defs::ApiKeyStore>,
) -> Result<(), Box<dyn std::error::Error>> {
    event!(Level::INFO, "Starting gRPC server at: {:?}", endpoint);

    let auth_interceptor = interceptors::AuthInterceptor::new(keys);

    let router = Server::builder()
        .layer(InterceptorLayer::new(auth_interceptor))
        .add_service(VectorDbServer::new(vector_db_service));

    match endpoint {
        ServerEndpoint::Address(addr) => {
            router.serve(addr).await.map_err(|err| {
                event!(
                    Level::ERROR,
                    "Failed to start gRPC server with address: {:?}",
                    err
                );
                Status::internal(format!("Failed to start server with address: {}", err))
            })?;
        }
        ServerEndpoint::Listener(listener) => {
            router
                .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
                .await
                .map_err(|err| {
                    event!(
                        Level::ERROR,
                        "Failed to start gRPC server with listener: {:?}",
                        err
                    );
                    Status::internal(format!("Failed to start server with listener: {}", err))
                })?;
        }
    }
    Ok(())
}
