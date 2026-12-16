### Build

Clone the repository and run `cargo build --bin grpc_server` to build the binary of the gRPC server crate.

You can than then start the gRPC server by running:

```bash
cargo run --bin grpc_server
```

### Configuration

The unified server reads these from the environment (or a `.env` file) : 

```bash
VORTEXDB_KEYS_FILE=./keys.json   # required - JSON file of API keys (see keys.example.json)
DIMENSION=512                    # dimension of the `default` collection

GRPC_HOST=127.0.0.1              # defaults to 127.0.0.1
GRPC_PORT=50051                  # defaults to 50051
HTTP_HOST=127.0.0.1
HTTP_PORT=3000
DISABLE_HTTP=false               # set true to run only the gRPC server
STORAGE_TYPE=inmemory            # inmemory / rocksdb
INDEX_TYPE=flat                  # flat / kdtree / hnsw
SIMILARITY=cosine                # cosine / euclidean / manhattan / hamming
DATA_PATH=./data                 # defaults to a temporary directory
LOGGING=true

VORTEXDB_ROOT_PASSWORD=your-root-password   # leave unset to disable CreateCollection/DeleteCollection
```


### Collections

Requests are routed to a collection by the `collection_id` field on each request
message (`InsertVectorRequest`, `SearchRequest`, `PointReference` and the batch
variants). 

*NOTE : An omitted or empty `collection_id` routes to the `default` collection.*

Collection management is exposed as four additional RPCs on the `VectorDB`
service: `CreateCollection`, `GetCollection`, `ListCollections` and
`DeleteCollection`.

`CreateCollection` and `DeleteCollection` are privileged. Besides a `readwrite`
API key they also require the server's root password, sent as the
`x-root-password` metadata header alongside `authorization`:

```bash
grpcurl -plaintext \
  -proto proto/vector-db.proto \
  -H "authorization: Bearer <your-api-key>" \
  -H "x-root-password: <root-password>" \
  -d '{"collection_id": {"id": "products"}, "dimension": 4,
       "similarity": "Cosine", "index_type": "Flat"}' \
  localhost:50051 vectordb.VectorDB/CreateCollection
```

The root password is configured with the `VORTEXDB_ROOT_PASSWORD` environment
variable. If it is not set, the collection lifecycle RPCs are disabled and return
`FAILED_PRECONDITION`; a missing or incorrect password returns
`PERMISSION_DENIED`.

`GetCollection` and `ListCollections` are read-only and need only a valid API
key.

Each collection has its own dimension, similarity metric and index type, so
`CreateCollection` takes those as part of the request. Collections are persisted
in `<DATA_PATH>/catalog.json` and reopened on startup — see the
[`api` crate README](../api/README.md) for the manager API, on-disk layout and
guarantees.

### Testing

The [vector-db.proto](proto/vector-db.proto) can be imported into any gRPC client.
