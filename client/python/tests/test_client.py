import pytest
from unittest.mock import Mock

from vortexdb.client import VortexDB
from vortexdb.connection import GRPCConnection
from vortexdb.grpc import vector_db_pb2
from vortexdb.models import ContentType, DenseVector, FieldType, Filter, FilterMode, FilterOp, Payload, Point, SearchQuery, Similarity


@pytest.fixture
def mock_connection(monkeypatch):
    """
    Replace GRPCConnection with a mock instance.
    """
    conn = Mock(spec=GRPCConnection)
    monkeypatch.setattr("vortexdb.client.GRPCConnection", lambda _: conn)
    return conn


@pytest.fixture
def client(mock_connection):
    return VortexDB(
        grpc_url="localhost:50051",
        api_key="secret",
    )


# Insert


def test_insert_success(client, mock_connection):
    response = Mock()
    response.id = Mock()
    response.id.value = "point-123"

    mock_connection.call.return_value = response

    vector = DenseVector([1, 2, 3])
    payload = Payload.text("hello")

    point_id = client.insert(vector=vector, payload=payload)

    assert point_id == "point-123"


def test_insert_rejects_invalid_vector(client):
    with pytest.raises(TypeError):
        client.insert(
            vector=[1, 2, 3],  # not DenseVector
            payload=Payload.text("hello"),
        )

def test_insert_request_carries_metadata(client, mock_connection):
    response = Mock()
    response.id = Mock(value="p1")
    mock_connection.call.return_value = response

    client.insert(
        vector=DenseVector([1, 2, 3]),
        payload=Payload.text("hello", {"age": 23, "tags": ["a"]}),
    )

    request = mock_connection.call.call_args.args[1]
    assert request.payload.metadata["age"].integer_value == 23
    assert request.payload.metadata["tags"].list_value.values[0].string_value == "a"


# Batch Insert


def test_batch_insert_success(client, mock_connection):
    response = Mock()
    response.ids = [
        Mock(id=Mock(value="p1")),
        Mock(id=Mock(value="p2")),
    ]
    mock_connection.call.return_value = response
    items = [
        (DenseVector([1, 2, 3]), Payload.text("a")),
        (DenseVector([4, 5, 6]), Payload.text("b")),
    ]
    result = client.batch_insert(items=items)
    assert result == ["p1", "p2"]


def test_batch_insert_invalid_items_type(client):
    with pytest.raises(TypeError):
        client.batch_insert(items="not-a-list")


def test_batch_insert_invalid_tuple_structure(client):
    items = [
        (DenseVector([1, 2, 3]),),  # only one element
    ]
    with pytest.raises(TypeError):
        client.batch_insert(items=items)


def test_batch_insert_invalid_vector(client):
    items = [
        ([1, 2, 3], Payload.text("a")),  # not DenseVector
    ]
    with pytest.raises(TypeError):
        client.batch_insert(items=items)

def test_batch_insert_request_carries_metadata(client, mock_connection):
    response = Mock()
    response.ids = [Mock(id=Mock(value="p1"))]
    mock_connection.call.return_value = response

    client.batch_insert(
        items=[(DenseVector([1, 2, 3]), Payload.text("a", {"age": 1}))]
    )

    request = mock_connection.call.call_args.args[1]
    assert request.vectors[0].payload.metadata["age"].integer_value == 1


# Get


def test_get_point_success(client, mock_connection):
    proto_point = Mock()
    proto_point.id.id.value = "point-123"
    proto_point.vector.values = [1, 2, 3]
    proto_point.payload.content_type = ContentType.TEXT.to_proto()
    proto_point.payload.content = "hello"
    proto_point.payload.metadata = {}

    mock_connection.call.return_value = proto_point

    point = client.get(point_id="point-123")

    assert isinstance(point, Point)
    assert point.id == "point-123"
    assert point.payload.content == "hello"


def test_get_point_not_found(client, mock_connection):
    mock_connection.call.return_value = None

    result = client.get(point_id="missing")

    assert result is None

def test_get_point_preserves_metadata(client, mock_connection):
    mock_connection.call.return_value = vector_db_pb2.Point(
        id=vector_db_pb2.PointID(id=vector_db_pb2.UUID(value="p1")),
        vector=vector_db_pb2.DenseVector(values=[1, 2, 3]),
        payload=vector_db_pb2.Payload(
            content_type=vector_db_pb2.Text,
            content="hello",
            metadata={"age": vector_db_pb2.Value(integer_value=23)},
        ),
    )

    point = client.get(point_id="p1")
    assert point.payload.metadata == {"age": 23}



# Delete


def test_delete_success(client, mock_connection):
    mock_connection.call.return_value = None

    client.delete(point_id="point-123")

    mock_connection.call.assert_called_once()


# Search


def test_search_success(client, mock_connection):
    mock_connection.call.return_value = Mock(
        result_point_ids=[
            Mock(id=Mock(value="p1")),
            Mock(id=Mock(value="p2")),
        ],
        scores=[0.1, 0.2],
    )

    results = client.search(
        vector=DenseVector([1, 2, 3]),
        similarity=Similarity.COSINE,
        limit=2,
    )

    assert results == [("p1", 0.1), ("p2", 0.2)]


def test_search_accepts_ef(client, mock_connection):
    mock_connection.call.return_value = Mock(result_point_ids=[], scores=[])

    client.search(
        vector=DenseVector([1, 2, 3]),
        similarity=Similarity.COSINE,
        limit=2,
        ef=128,
    )

    request = mock_connection.call.call_args.args[1]
    assert request.ef == 128


def test_search_invalid_vector(client):
    with pytest.raises(TypeError):
        client.search(
            vector=[1, 2, 3],
            similarity=Similarity.COSINE,
            limit=2,
        )


def test_batch_search_accepts_ef(client, mock_connection):
    mock_connection.call.return_value = Mock(results=[])

    client.batch_search(
        queries=[
            (DenseVector([1, 2, 3]), Similarity.COSINE, 2),
            (DenseVector([4, 5, 6]), Similarity.COSINE, 1),
        ],
        ef=256,
    )

    request = mock_connection.call.call_args.args[1]
    assert [query.ef for query in request.queries] == [256, 256]

def test_search_passes_filter_and_filter_mode(client, mock_connection):
    mock_connection.call.return_value = Mock(result_point_ids=[], scores=[])

    client.search(
        vector=DenseVector([1, 0, 0]),
        similarity=Similarity.COSINE,
        limit=5,
        filter=Filter.condition("age", FilterOp.GT, 20),
        filter_mode=FilterMode.PRE,
    )

    request = mock_connection.call.call_args.args[1]
    assert request.filter.condition.key == "age"
    assert request.filter.condition.op == vector_db_pb2.Gt
    assert request.filter.condition.value.integer_value == 20
    assert request.filter_mode == vector_db_pb2.Pre


def test_search_from_query_carries_filter_ef_and_mode(client, mock_connection):
    mock_connection.call.return_value = Mock(result_point_ids=[], scores=[])
    query = SearchQuery(
        DenseVector([1, 0, 0]),
        Similarity.EUCLIDEAN,
        3,
        ef=64,
        filter=Filter.condition("city", FilterOp.EQ, "delhi"),
        filter_mode=FilterMode.INLINE,
    )

    client.search(query=query)

    request = mock_connection.call.call_args.args[1]
    assert request.ef == 64
    assert request.filter.condition.key == "city"
    assert request.filter.condition.value.string_value == "delhi"
    assert request.filter_mode == vector_db_pb2.Inline


def test_search_rejects_invalid_filter_and_mode(client):
    with pytest.raises(TypeError):
        client.search(
            vector=DenseVector([1, 0, 0]),
            similarity=Similarity.COSINE,
            limit=1,
            filter="nope",
        )
    with pytest.raises(TypeError):
        client.search(
            vector=DenseVector([1, 0, 0]),
            similarity=Similarity.COSINE,
            limit=1,
            filter_mode="pre",
        )


# Batch Search


def test_batch_search_full_tuple(client, mock_connection):
    mock_connection.call.return_value = Mock(
        results=[
            Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
            Mock(result_point_ids=[Mock(id=Mock(value="p2"))], scores=[0.5]),
        ]
    )
    queries = [
        (DenseVector([1, 2, 3]), Similarity.COSINE, 2),
        (DenseVector([4, 5, 6]), Similarity.EUCLIDEAN, 1),
    ]
    result = client.batch_search(queries=queries)
    assert result == [[("p1", 0.5)], [("p2", 0.5)]]


def test_batch_search_vectors_with_global_params(client, mock_connection):
    mock_connection.call.return_value = Mock(
        results=[
            Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
        ]
    )
    queries = [DenseVector([1, 2, 3])]
    result = client.batch_search(
        queries=queries,
        similarity=Similarity.MANHATTAN,
        limit=2,
    )
    assert result == [[("p1", 0.5)]]


def test_batch_search_vector_similarity_with_global_limit(client, mock_connection):
    mock_connection.call.return_value = Mock(
        results=[
            Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
        ]
    )
    queries = [
        (DenseVector([1, 2, 3]), Similarity.COSINE),
    ]
    result = client.batch_search(
        queries=queries,
        limit=2,
    )
    assert result == [[("p1", 0.5)]]


def test_batch_search_searchquery_objects(client, mock_connection):
    mock_connection.call.return_value = Mock(
        results=[
            Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
        ]
    )
    queries = [
        SearchQuery(DenseVector([1, 2, 3]), Similarity.COSINE, 2),
    ]
    result = client.batch_search(queries=queries)
    assert result == [[("p1", 0.5)]]

def test_batch_search_passes_per_query_and_global_filters(client, mock_connection):
    mock_connection.call.return_value = Mock(results=[])
    filt = Filter.condition("age", FilterOp.GT, 20)

    client.batch_search(
        queries=[
            (DenseVector([1, 0, 0]), Similarity.COSINE, 1, filt, FilterMode.PRE),
            (DenseVector([0, 1, 0]), Similarity.COSINE, 2),
        ],
        filter_mode=FilterMode.POST,
    )

    request = mock_connection.call.call_args.args[1]
    assert request.queries[0].filter.condition.key == "age"
    assert request.queries[0].filter_mode == vector_db_pb2.Pre
    assert not request.queries[1].HasField("filter")
    assert request.queries[1].filter_mode == vector_db_pb2.Post


def test_batch_search_global_filter_applied(client, mock_connection):
    mock_connection.call.return_value = Mock(results=[])
    filt = Filter.condition("city", FilterOp.EQ, "delhi")

    client.batch_search(
        queries=[DenseVector([1, 0, 0])],
        similarity=Similarity.COSINE,
        limit=1,
        filter=filt,
        filter_mode=FilterMode.INLINE,
    )

    request = mock_connection.call.call_args.args[1]
    assert request.queries[0].filter.condition.value.string_value == "delhi"
    assert request.queries[0].filter_mode == vector_db_pb2.Inline



def test_batch_search_missing_globals_for_vector(client):
    queries = [DenseVector([1, 2, 3])]
    with pytest.raises(ValueError):
        client.batch_search(queries=queries)


def test_batch_search_missing_limit(client):
    queries = [
        (DenseVector([1, 2, 3]), Similarity.COSINE),
    ]
    with pytest.raises(ValueError):
        client.batch_search(queries=queries)


def test_batch_search_invalid_format(client):
    queries = ["invalid"]
    with pytest.raises(TypeError):
        client.batch_search(queries=queries)


# Payload Index


def test_create_index(client, mock_connection):
    client.create_index(field_name="age", field_type=FieldType.INTEGER)
    request = mock_connection.call.call_args.args[1]
    assert request.field_name == "age"
    assert request.field_type == vector_db_pb2.Integer


def test_create_index_rejects_invalid_args(client):
    with pytest.raises(TypeError):
        client.create_index(field_name=1, field_type=FieldType.INTEGER)
    with pytest.raises(TypeError):
        client.create_index(field_name="age", field_type="integer")


def test_list_indexes(client, mock_connection):
    mock_connection.call.return_value = Mock(fields=["age", "city"])
    assert client.list_indexes() == ["age", "city"]
    assert isinstance(
        mock_connection.call.call_args.args[1], vector_db_pb2.ListIndexesRequest
    )


def test_drop_index(client, mock_connection):
    client.drop_index(field_name="age")
    assert mock_connection.call.call_args.args[1].field_name == "age"
    with pytest.raises(TypeError):
        client.drop_index(field_name=1)


# Close


def test_close_closes_connection(client, mock_connection):
    client.close()
    mock_connection.close.assert_called_once()


def test_context_manager_closes_connection(monkeypatch):
    conn = Mock(spec=GRPCConnection)
    monkeypatch.setattr("vortexdb.client.GRPCConnection", lambda _: conn)

    with VortexDB(
        grpc_url="localhost:50051",
        api_key="secret",
    ) as db:
        assert db is not None

    conn.close.assert_called_once()
