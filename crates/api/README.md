The `api` crate is the application layer both transports sit on. With collections,
a process no longer owns a single database: it owns a `CollectionManager`, which
maps a collection name to a `VectorDb` instance with its **own storage engine,
index, dimension, similarity metric and index type**.

A collection is just an instance of `VectorDb`; `CollectionManager` adds naming,
routing and persistence on top.

`CollectionManager::new` takes:

- `root` — the data directory (`DATA_PATH`). Collections live under
  `<root>/collections/<name>`.
- `defaults` — a `DbConfig` used to seed the `default` collection and as the
  template for every collection created later (`storage_type` and the HNSW /
  KD-tree parameters are inherited from it).

## Methods

| Method | Description |
| --- | --- |
| `new(root, defaults) -> Result<Self>` | Ensures the collections directory exists, loads the catalog (or seeds `default` from `defaults`), opens every registered collection, and warns about unregistered directories. |
| `get(name) -> Result<Arc<VectorDb>>` | Resolves a collection handle. An empty name resolves to `default`. |
| `describe(name) -> Result<CollectionSpec>` | Returns a collection's schema. Reads only the in-memory registry — never opens storage. |
| `create(spec) -> Result<Arc<VectorDb>>` | Validates the name, creates the storage + index at `<root>/collections/<id>`, registers it and persists the catalog. |
| `list() -> Result<Vec<CollectionSpec>>` | All registered collections, sorted by `id`. |
| `delete(name) -> Result<()>` | Unregisters, persists the catalog, then removes the directory. `default` cannot be deleted. |

## Routing and the default collection

- An **empty** collection name resolves to `default`.
- `default` is always present: `new` seeds it from `defaults` whenever the
  catalog does not account for it, and `delete` refuses to remove it
  (`ReservedCollection`).

## On-disk layout

```
<DATA_PATH>/
  catalog.json          # registry: name -> CollectionSpec
  collections/
    default/            # RocksDB directory (unused when STORAGE_TYPE=inmemory)
    products/
```

`catalog.json`:

```json
{
  "version": 1,
  "collections": {
    "default": {
      "id": "default",
      "dimension": 3,
      "similarity": "Cosine",
      "index_type": "Flat"
    }
  }
}
```

Collection names are validated to `[A-Za-z0-9_-]`, at most 64 characters, non-empty.

## Errors

All fallible methods return `api::Result<T>`, i.e. `Result<T, ApiError>`.
Collection-related variants:

| Variant | Meaning |
| --- | --- |
| `CollectionNotFound { name }` | No registered collection with that name. |
| `CollectionAlreadyExists { name }` | The name is already registered. |
| `InvalidCollectionName { name }` | Name is empty, too long, or contains characters outside `[A-Za-z0-9_-]`. |
| `ReservedCollection { name }` | Attempt to delete `default`. |
| `CollectionDirectoryConflict { name, reason }` | The registry and filesystem disagree: an unregistered directory exists, or one could not be removed. |
| `CatalogError { reason }` | The catalog could not be read, parsed, serialised or written. |
