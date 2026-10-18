use crate::constants::{AUTHORIZATION_HEADER_KEY, ROOT_PASSWORD_HEADER_KEY};
use crate::service::vectordb::vector_db_client::VectorDbClient;
use crate::service::vectordb::{
    CollectionId, CollectionInfo, ContentType, DenseVector, IndexType as ProtoIndexType,
    InsertVectorRequest, ListCollectionsRequest, Payload, PointId, PointReference, SearchRequest,
    Similarity as ProtoSimilarity, Uuid,
};
use crate::service::{VectorDBService, run_server};
use crate::utils::ServerEndpoint;
use api::DbConfig;
use defs::{ApiKeyEntry, ApiKeyRole, ApiKeyStore, Similarity};
use index::{IndexType, hnsw::HnswConfig, kd_tree::KDTreeConfig};
use std::net::SocketAddr;
use std::sync::Arc;
use storage::StorageType;
use tempfile::{TempDir, tempdir};
use tonic::transport::Channel;

// Inspired from https://github.com/hyperium/tonic/discussions/924#discussioncomment-9854088

const TEST_AUTH_BEARER_TOKEN: &str = "123";
const TEST_READONLY_BEARER_TOKEN: &str = "456";
const TEST_ROOT_PASSWORD: &str = "root-secret";

fn append_test_auth_header<T>(request: &mut tonic::Request<T>, token: &str) {
    let auth_value = format!("Bearer {}", token);
    request
        .metadata_mut()
        .insert(AUTHORIZATION_HEADER_KEY, auth_value.parse().unwrap());
}

fn append_root_password<T>(request: &mut tonic::Request<T>, password: &str) {
    request
        .metadata_mut()
        .insert(ROOT_PASSWORD_HEADER_KEY, password.parse().unwrap());
}

async fn start_test_server() -> Result<(SocketAddr, TempDir), Box<dyn std::error::Error>> {
    start_test_server_with_root_password(Some(TEST_ROOT_PASSWORD)).await
}

async fn start_test_server_with_root_password(
    root_password: Option<&str>,
) -> Result<(SocketAddr, TempDir), Box<dyn std::error::Error>> {
    // using a temporary directory for db datapath
    let temp_dir = tempdir().unwrap();

    let db_config = DbConfig {
        storage_type: StorageType::RocksDb,
        index_type: IndexType::Flat,
        data_path: temp_dir.path().to_path_buf(),
        dimension: 3,
        similarity: Similarity::Cosine,
        hnsw_config: HnswConfig::default(),
        kd_tree_config: KDTreeConfig::default(),
    };

    let manager =
        api::collection::CollectionManager::new(temp_dir.path().to_path_buf(), db_config)?;

    // Another collection to prove requests are routed by collection_id
    manager.create(api::collection::CollectionSpec {
        id: "products".to_string(),
        dimension: 3,
        similarity: Similarity::Cosine,
        index_type: IndexType::Flat,
    })?;

    let keys = Arc::new(ApiKeyStore::new(vec![
        ApiKeyEntry {
            name: "test".to_string(),
            role: ApiKeyRole::ReadWrite,
            key: TEST_AUTH_BEARER_TOKEN.to_string(),
        },
        ApiKeyEntry {
            name: "test-readonly".to_string(),
            role: ApiKeyRole::ReadOnly,
            key: TEST_READONLY_BEARER_TOKEN.to_string(),
        },
    ]));

    let vector_db_service =
        VectorDBService::new(Arc::new(manager), root_password.map(str::to_string), false);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let listener_addr = listener.local_addr()?;

    tokio::spawn(async move {
        let _ = run_server(vector_db_service, ServerEndpoint::Listener(listener), keys)
            .await
            .inspect_err(|err| panic!("Could not start test server : {:?}", err));
    });

    Ok((listener_addr, temp_dir))
}

async fn create_test_client(
    server_addr: SocketAddr,
) -> Result<VectorDbClient<Channel>, Box<dyn std::error::Error>> {
    let channel = Channel::from_shared(format!("http://{}", server_addr))
        .unwrap()
        .connect()
        .await?;
    Ok(VectorDbClient::new(channel))
}

#[tokio::test]
async fn test_grpc_server_start() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // insert a test vector
    let test_vec = vec![1.0, 2.0, 3.0];

    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        payload: Some(Payload::default()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let status = client.insert_vector(request).await.is_ok();
    assert!(status);
}

#[tokio::test]
async fn test_insert_vector_rpc() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // insert a test vector
    let test_vec = vec![1.0, 2.0, 3.0];

    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        payload: Some(Payload {
            content_type: ContentType::Text as i32,
            content: "test".to_string(),
        }),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.insert_vector(request).await;

    // check if request is successful
    assert!(resp.is_ok());

    // check if the vector is actually present in the database
    let inserted = resp.unwrap().into_inner();
    let mut request = tonic::Request::new(PointReference {
        id: Some(inserted),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    let resp = client.get_point(request).await;

    // check if request is successful
    assert!(resp.is_ok());
    let point = resp.unwrap().into_inner();
    assert_eq!(point.vector.unwrap().values, test_vec);

    // payload assertions
    let payload = point.payload.unwrap();
    assert_eq!(payload.content_type, ContentType::Text as i32);
    assert_eq!(payload.content, "test");

    // insert a new vector with mismatched dimensions
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: vec![1.0, 2.0],
        }),
        payload: Some(Payload::default()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.insert_vector(request).await;

    // request must fail
    assert!(resp.is_err());
}

#[tokio::test]
async fn test_delete_vector_rpc() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // insert a test vector
    let test_vec = vec![1.0, 2.0, 3.0];
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        payload: Some(Payload::default()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.insert_vector(request).await;

    // check if request is successful
    assert!(resp.is_ok());
    let point = resp.unwrap().into_inner();

    // delete the vector
    let mut request = tonic::Request::new(PointReference {
        id: Some(point.clone()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.delete_point(request).await;

    // check if request is successful
    assert!(resp.is_ok());

    // verify that the vector is deleted
    let mut request = tonic::Request::new(PointReference {
        id: Some(point),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.get_point(request).await;

    // request must fail since the vector is deleted
    assert!(resp.is_err());
}

#[tokio::test]
async fn test_search_vector_rpc() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // insert a test vector
    let test_vec = vec![1.0, 2.0, 3.0];
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        payload: Some(Payload::default()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.insert_vector(request).await;

    // check if request is successful
    assert!(resp.is_ok());
    let point = resp.unwrap().into_inner();

    let query_vec = vec![2.0, 2.0, 2.0];

    // search for the vector
    let mut request = tonic::Request::new(SearchRequest {
        query_vector: Some(DenseVector {
            values: query_vec.clone(),
        }),
        similarity: 0, // euclidean distance
        limit: 1,
        ef: 0,
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);

    let resp = client.search_points(request).await;

    // check if request is successful
    assert!(resp.is_ok());
    let result = resp.unwrap().into_inner();

    // 1 vector has to be returned
    assert_eq!(result.result_point_ids.len(), 1);

    // check if the returned point id matches the inserted point id
    assert_eq!(result.result_point_ids[0], PointId { id: point.id });
    assert_eq!(result.scores, vec![2f32.sqrt()]);
}

#[tokio::test]
async fn test_unauthorized_rpc() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // insert a test vector
    let test_vec = vec![1.0, 2.0, 3.0];
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        payload: Some(Payload::default()),
        collection_id: None,
    });

    append_test_auth_header(&mut request, "43121");
    let resp = client.insert_vector(request).await;

    // request must fail
    assert!(resp.is_err());
}

#[tokio::test]
async fn test_readonly_key_cannot_write() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: vec![1.0, 2.0, 3.0],
        }),
        payload: Some(Payload::default()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_READONLY_BEARER_TOKEN);

    let resp = client.insert_vector(request).await;

    assert_eq!(resp.unwrap_err().code(), tonic::Code::PermissionDenied);
}

#[tokio::test]
async fn test_readonly_key_can_search() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    let mut request = tonic::Request::new(SearchRequest {
        query_vector: Some(DenseVector {
            values: vec![1.0, 2.0, 3.0],
        }),
        similarity: 0,
        limit: 1,
        ef: 0,
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_READONLY_BEARER_TOKEN);

    let resp = client.search_points(request).await;

    assert!(resp.is_ok());
}

fn collection(name: &str) -> Option<CollectionId> {
    Some(CollectionId {
        id: name.to_string(),
    })
}

#[tokio::test]
async fn test_points_are_isolated_per_collection() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    let test_vec = vec![1.0, 2.0, 3.0];

    // insert into "products"
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        payload: Some(Payload {
            content_type: ContentType::Text as i32,
            content: "in products".to_string(),
        }),
        collection_id: collection("products"),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    let point_id = client.insert_vector(request).await.unwrap().into_inner();

    let mut request = tonic::Request::new(PointReference {
        id: Some(point_id.clone()),
        collection_id: collection("products"),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    let point = client.get_point(request).await.unwrap().into_inner();
    assert_eq!(point.vector.unwrap().values, test_vec);

    // "products" has its own index, so search works
    let mut request = tonic::Request::new(SearchRequest {
        query_vector: Some(DenseVector {
            values: test_vec.clone(),
        }),
        similarity: 0,
        limit: 5,
        ef: 0,
        collection_id: collection("products"),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    let found = client.search_points(request).await.unwrap().into_inner();
    assert_eq!(found.result_point_ids.len(), 1);

    // it is NOT visible from the default collection
    let mut request = tonic::Request::new(PointReference {
        id: Some(point_id.clone()),
        collection_id: None,
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.get_point(request).await.unwrap_err().code(),
        tonic::Code::NotFound
    );

    // an unknown collection name is rejected rather than silently routed to default
    let mut request = tonic::Request::new(PointReference {
        id: Some(point_id),
        collection_id: collection("nope"),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.get_point(request).await.unwrap_err().code(),
        tonic::Code::NotFound
    );
}

fn new_collection(name: &str, dimension: u64) -> CollectionInfo {
    CollectionInfo {
        collection_id: Some(CollectionId {
            id: name.to_string(),
        }),
        dimension,
        similarity: ProtoSimilarity::Cosine as i32,
        index_type: ProtoIndexType::Flat as i32,
    }
}

#[tokio::test]
async fn test_create_collection_rpc() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // create a collection whose dimension differs from 'default' (which is 3)
    let mut request = tonic::Request::new(new_collection("analytics", 4));
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, TEST_ROOT_PASSWORD);

    let created = client
        .create_collection(request)
        .await
        .unwrap()
        .into_inner();
    assert_eq!(created.dimension, 4);
    assert_eq!(created.collection_id.unwrap().id, "analytics");

    // the new collection is immediately usable, at its own dimension
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: vec![1.0, 2.0, 3.0, 4.0],
        }),
        payload: Some(Payload::default()),
        collection_id: collection("analytics"),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert!(client.insert_vector(request).await.is_ok());

    // and a 3-dimension vector is rejected there
    let mut request = tonic::Request::new(InsertVectorRequest {
        vector: Some(DenseVector {
            values: vec![1.0, 2.0, 3.0],
        }),
        payload: Some(Payload::default()),
        collection_id: collection("analytics"),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.insert_vector(request).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );

    // creating the same name twice is refused
    let mut request = tonic::Request::new(new_collection("analytics", 4));
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, TEST_ROOT_PASSWORD);
    assert_eq!(
        client.create_collection(request).await.unwrap_err().code(),
        tonic::Code::AlreadyExists
    );
}

#[tokio::test]
async fn test_get_list_and_delete_collection_rpc() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // creates "products" at dimension 3 with Cosine/Flat
    let mut request = tonic::Request::new(CollectionId {
        id: "products".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    let info = client.get_collection(request).await.unwrap().into_inner();
    assert_eq!(info.dimension, 3);
    assert_eq!(info.similarity, ProtoSimilarity::Cosine as i32);
    assert_eq!(info.index_type, ProtoIndexType::Flat as i32);

    // unknown name
    let mut request = tonic::Request::new(CollectionId {
        id: "nope".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.get_collection(request).await.unwrap_err().code(),
        tonic::Code::NotFound
    );

    // list both collections
    let mut request = tonic::Request::new(ListCollectionsRequest {});
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    let listed = client.list_collections(request).await.unwrap().into_inner();
    let names: Vec<String> = listed
        .collections
        .into_iter()
        .map(|c| c.collection_id.unwrap().id)
        .collect();
    assert_eq!(names, ["default", "products"].map(String::from));

    // delete "products"
    let mut request = tonic::Request::new(CollectionId {
        id: "products".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, TEST_ROOT_PASSWORD);
    assert!(client.delete_collection(request).await.is_ok());

    let mut request = tonic::Request::new(CollectionId {
        id: "products".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.get_collection(request).await.unwrap_err().code(),
        tonic::Code::NotFound
    );

    // deleting again is NotFound
    let mut request = tonic::Request::new(CollectionId {
        id: "products".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, TEST_ROOT_PASSWORD);
    assert_eq!(
        client.delete_collection(request).await.unwrap_err().code(),
        tonic::Code::NotFound
    );

    // deleting "default" is refused
    let mut request = tonic::Request::new(CollectionId {
        id: "default".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, TEST_ROOT_PASSWORD);
    assert_eq!(
        client.delete_collection(request).await.unwrap_err().code(),
        tonic::Code::FailedPrecondition
    );
}

#[tokio::test]
async fn test_lifecycle_rpcs_require_root_password() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    // no root-pwd metadata at all
    let mut request = tonic::Request::new(new_collection("analytics", 4));
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.create_collection(request).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );

    // wrong pwd
    let mut request = tonic::Request::new(new_collection("analytics", 4));
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, "not-the-password");
    assert_eq!(
        client.create_collection(request).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );

    // delete without the pwd
    let mut request = tonic::Request::new(CollectionId {
        id: "products".to_string(),
    });
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert_eq!(
        client.delete_collection(request).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );

    let mut request = tonic::Request::new(ListCollectionsRequest {});
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert!(client.list_collections(request).await.is_ok());
}

fn point_reference(value: &str) -> PointReference {
    PointReference {
        id: Some(PointId {
            id: Some(Uuid {
                value: value.to_string(),
            }),
        }),
        collection_id: None,
    }
}

#[tokio::test]
async fn test_malformed_point_id_is_rejected() {
    let (server_addr, _temp_dir) = start_test_server().await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    for bad in ["not-a-uuid", ""] {
        let mut request = tonic::Request::new(point_reference(bad));
        append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
        assert_eq!(
            client.get_point(request).await.unwrap_err().code(),
            tonic::Code::InvalidArgument,
            "get_point should reject {bad:?} with INVALID_ARGUMENT"
        );

        let mut request = tonic::Request::new(point_reference(bad));
        append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
        assert_eq!(
            client.delete_point(request).await.unwrap_err().code(),
            tonic::Code::InvalidArgument,
            "delete_point should reject {bad:?} with INVALID_ARGUMENT"
        );
    }
}

#[tokio::test]
async fn test_lifecycle_rpcs_disabled_without_configured_password() {
    let (server_addr, _temp_dir) = start_test_server_with_root_password(None).await.unwrap();
    let mut client = create_test_client(server_addr).await.unwrap();

    let mut request = tonic::Request::new(new_collection("analytics", 4));
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    append_root_password(&mut request, "anything");
    assert_eq!(
        client.create_collection(request).await.unwrap_err().code(),
        tonic::Code::FailedPrecondition
    );

    let mut request = tonic::Request::new(ListCollectionsRequest {});
    append_test_auth_header(&mut request, TEST_AUTH_BEARER_TOKEN);
    assert!(client.list_collections(request).await.is_ok());
}
