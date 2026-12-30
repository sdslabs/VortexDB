from vortexdb.grpc import vector_db_pb2
from vortexdb.models import DenseVector, FieldType, Filter, FilterMode, Payload, SearchQuery, Similarity


def build_insert_request(
    *,
    vector: DenseVector,
    payload: Payload,
) -> vector_db_pb2.InsertVectorRequest:
    return vector_db_pb2.InsertVectorRequest(
        vector=vector.to_proto(),
        payload=payload.to_proto(),
    )


def build_batch_insert_request(
    *,
    items: list[tuple[DenseVector, Payload]],
) -> vector_db_pb2.InsertVectorsBatchRequest:
    if not isinstance(items, (list, tuple)):
        raise TypeError("Items must be a list of (DenseVector, Payload) tuples")

    if not items:
        raise ValueError("Items cannot be empty")

    requests = []

    for i, pair in enumerate(items):
        if not isinstance(pair, (list, tuple)) or len(pair) != 2:
            raise TypeError(f"items[{i}] must be a tuple of (DenseVector, Payload)")

        vector, payload = pair
        if not isinstance(vector, DenseVector):
            raise TypeError(
                f"items[{i}][0] must be a DenseVectorUse: DenseVector([1.0, 2.0, 3.0])"
            )

        if not isinstance(payload, Payload):
            raise TypeError(f"items[{i}][1] must be Payload")

        requests.append(build_insert_request(vector=vector, payload=payload))

    return vector_db_pb2.InsertVectorsBatchRequest(vectors=requests)


def build_point_id_request(point_id: str) -> vector_db_pb2.PointID:
    return vector_db_pb2.PointID(id=vector_db_pb2.UUID(value=point_id))

def build_search_request(
    *,
    vector: DenseVector,
    similarity: Similarity,
    limit: int,
    ef: int | None = None,
    filter: Filter | None = None,
    filter_mode: FilterMode | None = None,
) -> vector_db_pb2.SearchRequest:
    request = vector_db_pb2.SearchRequest(
        query_vector=vector.to_proto(),
        similarity=similarity.to_proto(),
        limit=limit,
        ef=ef or 0,
    )
    if filter is not None:
        request.filter.CopyFrom(filter.to_proto())
    if filter_mode is not None:
        request.filter_mode = filter_mode.to_proto()
    return request

def normalize_batch_queries(
    *,
    queries,
    similarity: Similarity | None = None,
    limit: int | None = None,
    filter: Filter | None = None,
    filter_mode: FilterMode | None = None,
) -> list[SearchQuery]:
    if not isinstance(queries, (list, tuple)):
        raise TypeError("queries must be a list")
    if not queries:
        raise ValueError("Queries cannot be empty")
    if filter is not None and not isinstance(filter, Filter):
        raise TypeError("filter must be a Filter")
    if filter_mode is not None and not isinstance(filter_mode, FilterMode):
        raise TypeError("filter_mode must be a FilterMode")

    global_mode = filter_mode or FilterMode.NO_FILTER
    normalized: list[SearchQuery] = []

    for i, q in enumerate(queries):
        if isinstance(q, SearchQuery):
            normalized.append(q)
            continue

        if isinstance(q, DenseVector):
            if similarity is None or limit is None:
                raise ValueError(f"queries[{i}] requires global similarity and limit")
            normalized.append(
                SearchQuery(q, similarity, limit, filter=filter, filter_mode=global_mode)
            )
            continue

        if isinstance(q, (list, tuple)):
            if len(q) == 3:
                vector, sim, lim = q
                if not isinstance(vector, DenseVector):
                    raise TypeError(f"queries[{i}][0] must be a DenseVector")
                if not isinstance(sim, Similarity):
                    raise TypeError(f"queries[{i}][1] must be Similarity")
                if not isinstance(lim, int):
                    raise TypeError(f"queries[{i}][2] must be an integer value")
                normalized.append(
                    SearchQuery(vector, sim, lim, filter=filter, filter_mode=global_mode)
                )
                continue

            if len(q) == 2:
                a, b = q
                if isinstance(a, DenseVector) and isinstance(b, Similarity):
                    if limit is None:
                        raise ValueError(f"queries[{i}] missing global limit")
                    normalized.append(
                        SearchQuery(a, b, limit, filter=filter, filter_mode=global_mode)
                    )
                    continue
                if isinstance(a, DenseVector) and isinstance(b, int):
                    if similarity is None:
                        raise ValueError(f"queries[{i}] missing global similarity")
                    normalized.append(
                        SearchQuery(a, similarity, b, filter=filter, filter_mode=global_mode)
                    )
                    continue

            if (
                len(q) == 5
                and isinstance(q[0], DenseVector)
                and isinstance(q[1], Similarity)
                and isinstance(q[2], int)
                and isinstance(q[3], Filter)
                and isinstance(q[4], FilterMode)
            ):
                normalized.append(
                    SearchQuery(q[0], q[1], q[2], filter=q[3], filter_mode=q[4])
                )
                continue

            if (
                len(q) == 4
                and isinstance(q[0], DenseVector)
                and isinstance(q[1], Similarity)
                and isinstance(q[2], int)
                and isinstance(q[3], Filter)
            ):
                normalized.append(
                    SearchQuery(q[0], q[1], q[2], filter=q[3], filter_mode=global_mode)
                )
                continue

        raise TypeError(f"Invalid query format at index {i}")

    return normalized


def build_batch_search_request(
    *,
    queries: list[SearchQuery],
    ef: int | None = None,
) -> vector_db_pb2.SearchPointsBatchRequest:
    if not isinstance(queries, (list, tuple)):
        raise TypeError("queries must be a list of SearchQuery")
    if not queries:
        raise ValueError("Queries cannot be empty")

    requests = []
    for i, q in enumerate(queries):
        if not isinstance(q, SearchQuery):
            raise TypeError(f"queries[{i}] must be a SearchQuery")
        request = q.to_proto()
        if ef is not None:
            request.ef = ef
        requests.append(request)
    return vector_db_pb2.SearchPointsBatchRequest(queries=requests)

def build_create_index_request(
    *,
    field_name: str,
    field_type: FieldType,
) -> vector_db_pb2.CreateIndexRequest:
    return vector_db_pb2.CreateIndexRequest(
        field_name=field_name,
        field_type=field_type.to_proto(),
    )


def build_list_indexes_request() -> vector_db_pb2.ListIndexesRequest:
    return vector_db_pb2.ListIndexesRequest()


def build_drop_index_request(*, field_name: str) -> vector_db_pb2.DropIndexRequest:
    return vector_db_pb2.DropIndexRequest(field_name=field_name)
