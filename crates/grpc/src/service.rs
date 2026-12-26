use std::str::FromStr;
use std::sync::Arc;

use crate::error::GrpcError;
use crate::interceptors;
use crate::service::vectordb::{
    ContentType, CreateIndexRequest, DropIndexRequest, ListIndexesRequest, ListIndexesResponse,
    Uuid,
};
use crate::utils::log_rpc;
use crate::{constants::SIMILARITY_PROTOBUFF_MAP, utils::ServerEndpoint};
use defs::SearchQueryInput;
use tonic::{Request, Response, Status, service::InterceptorLayer, transport::Server};
use tracing::{Level, event};
use uuid::Uuid as UuidCrate;
use vectordb::{
    DenseVector, InsertVectorRequest, InsertVectorsBatchRequest, InsertVectorsBatchResponse, Point,
    PointId, SearchPointsBatchRequest, SearchPointsBatchResponse, SearchRequest, SearchResponse,
    vector_db_server::{VectorDb, VectorDbServer},
};

pub mod vectordb {
    tonic::include_proto!("vectordb");
}

pub struct VectorDBService {
    pub vector_db: Arc<api::VectorDb>,
    pub logging: bool,
}

impl VectorDBService {
    pub fn new(vector_db: Arc<api::VectorDb>, logging: bool) -> Self {
        Self { vector_db, logging }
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
        let payload_metadata = crate::convertor::proto_map_to_json(payload.metadata)
            .map_err(Status::invalid_argument)?;

        let point_id = self.vector_db.insert(
            dense_vector.unwrap().values,
            defs::Payload {
                content_type: payload_type,
                content: payload_content,
                metadata: payload_metadata,
            },
        );

        let res = point_id.map_err(|e| Status::from(crate::error::GrpcError::from(e)))?;

        Ok(Response::new(PointId {
            id: Some(Uuid {
                value: res.to_string(),
            }),
        }))
    }

    async fn get_point(&self, request: Request<PointId>) -> Result<Response<Point>, Status> {
        log_rpc("get_point", self.logging);

        let inner_request = request.into_inner();

        let point_id = inner_request.id.unwrap_or_default().value;
        let point_opt = self
            .vector_db
            .get(UuidCrate::from_str(&point_id).unwrap())
            .map_err(|e| Status::from(crate::error::GrpcError::from(e)))?;

        // return error if not found
        let point = point_opt.ok_or(Status::not_found(format!("point not found: {}", point_id)))?;
        let payload = match point.payload {
            Some(p) => Some(vectordb::Payload {
                content_type: match p.content_type {
                    defs::ContentType::Text => ContentType::Text as i32,
                    defs::ContentType::Image => ContentType::Image as i32,
                },
                content: p.content,
                metadata: crate::convertor::json_map_to_proto(&p.metadata)
                    .map_err(Status::internal)?,
            }),
            None => None,
        };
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

        let filter = match search_request.filter {
            Some(f) => crate::convertor::filter_from_proto(f).map_err(Status::invalid_argument)?,
            None => None,
        };
        let filter_mode = crate::convertor::filter_mode_from_proto(search_request.filter_mode)
            .map_err(Status::invalid_argument)?;

        let result_point_ids = self
            .vector_db
            .search(SearchQueryInput {
                vector: query_vect.values,
                similarity: *similarity,
                limit: limit as usize,
                ef: (search_request.ef > 0).then_some(search_request.ef as usize),
                filter,
                filter_mode,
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

    async fn delete_point(&self, request: Request<PointId>) -> Result<Response<()>, Status> {
        log_rpc("delete_point", self.logging);
        interceptors::require_write_role(&request)?;

        let point_id = request.into_inner().id.unwrap_or_default().value;

        match self
            .vector_db
            .delete(UuidCrate::from_str(&point_id).unwrap())
        {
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
        let mut prepared = Vec::with_capacity(req.vectors.len());

        for vec in req.vectors {
            let dense_vector = vec
                .vector
                .ok_or_else(|| Status::invalid_argument("dense_vector is empty"))?;

            let payload = match vec.payload {
                Some(p) => Some(defs::Payload {
                    content_type: match ContentType::try_from(p.content_type)
                        .unwrap_or(ContentType::Text)
                    {
                        ContentType::Text => defs::ContentType::Text,
                        ContentType::Image => defs::ContentType::Image,
                    },
                    content: p.content,
                    metadata: crate::convertor::proto_map_to_json(p.metadata)
                        .map_err(Status::invalid_argument)?,
                }),
                None => None,
            };

            prepared.push((dense_vector.values, payload.unwrap_or_default()));
        }
        let mut ids = Vec::with_capacity(prepared.len());
        for (vector, payload) in prepared {
            let id = self
                .vector_db
                .insert(vector, payload)
                .map_err(|e| Status::from(crate::error::GrpcError::from(e)))?;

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

            let filter = match query.filter {
                Some(f) => crate::convertor::filter_from_proto(f)
                    .map_err(tonic::Status::invalid_argument)?,
                None => None,
            };
            let filter_mode = crate::convertor::filter_mode_from_proto(query.filter_mode)
                .map_err(Status::invalid_argument)?;

            let ids = self
                .vector_db
                .search(SearchQueryInput {
                    vector: query
                        .query_vector
                        .ok_or(tonic::Status::invalid_argument("missing query_vector"))?
                        .values,
                    similarity: *similarity,
                    limit: query.limit as usize,
                    ef: (query.ef > 0).then_some(query.ef as usize),
                    filter,
                    filter_mode,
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

    async fn create_index(
        &self,
        request: Request<CreateIndexRequest>,
    ) -> Result<Response<()>, Status> {
        log_rpc("create_index", self.logging);
        interceptors::require_write_role(&request)?;

        let inner = request.into_inner();
        let schema = crate::convertor::field_type_from_proto(inner.field_type)
            .map_err(Status::invalid_argument)?;

        self.vector_db
            .create_index(&inner.field_name, schema)
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(()))
    }

    async fn drop_index(&self, request: Request<DropIndexRequest>) -> Result<Response<()>, Status> {
        log_rpc("drop_index", self.logging);
        interceptors::require_write_role(&request)?;

        let inner = request.into_inner();

        self.vector_db
            .drop_index(&inner.field_name)
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(()))
    }

    async fn list_indexes(
        &self,
        _request: Request<ListIndexesRequest>,
    ) -> Result<Response<ListIndexesResponse>, Status> {
        log_rpc("list_indexes", self.logging);

        let fields = self
            .vector_db
            .list_indexes()
            .map_err(|e| Status::from(GrpcError::from(e)))?;

        Ok(Response::new(ListIndexesResponse { fields }))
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
