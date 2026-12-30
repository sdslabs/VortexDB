import asyncio
from unittest.mock import AsyncMock, Mock

import pytest

from vortexdb.async_client import AsyncVortexDB
from vortexdb.grpc import vector_db_pb2
from vortexdb.async_connection import AsyncGRPCConnection
from vortexdb.models import (
    ContentType,
    DenseVector,
    FieldType,
    Filter,
    FilterMode,
    FilterOp,
    Payload,
    Point,
    Similarity,
    SearchQuery,
)


@pytest.fixture
def mock_connection(monkeypatch):
    """
    Replace AsyncGRPCConnection with a mock instance.
    """
    conn = Mock(spec=AsyncGRPCConnection)
    conn.stub = Mock()
    conn.call = AsyncMock()
    conn.close = AsyncMock()
    monkeypatch.setattr("vortexdb.async_client.AsyncGRPCConnection", lambda _: conn)
    return conn


@pytest.fixture
def client(mock_connection):
    return AsyncVortexDB(
        grpc_url="localhost:50051",
        api_key="secret",
    )


def test_async_insert_success(client, mock_connection):
    async def run():
        response = Mock()
        response.id = Mock()
        response.id.value = "point-123"

        mock_connection.call.return_value = response

        point_id = await client.insert(
            vector=DenseVector([1, 2, 3]),
            payload=Payload.text("hello"),
        )

        assert point_id == "point-123"

    asyncio.run(run())


def test_async_insert_rejects_invalid_vector(client):
    async def run():
        with pytest.raises(TypeError):
            await client.insert(
                vector=[1, 2, 3],
                payload=Payload.text("hello"),
            )

    asyncio.run(run())

def test_async_insert_request_carries_metadata(client, mock_connection):
    async def run():
        response = Mock()
        response.id = Mock(value="p1")
        mock_connection.call.return_value = response

        await client.insert(
            vector=DenseVector([1, 2, 3]),
            payload=Payload.text("hello", {"age": 23}),
        )

        request = mock_connection.call.call_args.args[1]
        assert request.payload.metadata["age"].integer_value == 23

    asyncio.run(run())


# Batch Insert


def test_async_batch_insert_success(client, mock_connection):
    async def run():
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
        result = await client.batch_insert(items=items)
        assert result == ["p1", "p2"]

    asyncio.run(run())


def test_async_batch_insert_invalid_items_type(client):
    async def run():
        with pytest.raises(TypeError):
            await client.batch_insert(items="not-a-list")

    asyncio.run(run())


def test_async_batch_insert_invalid_tuple_structure(client):
    async def run():
        items = [
            (DenseVector([1, 2, 3]),),  # only one element
        ]
        with pytest.raises(TypeError):
            await client.batch_insert(items=items)

    asyncio.run(run())


def test_async_batch_insert_invalid_vector(client):
    async def run():
        items = [
            ([1, 2, 3], Payload.text("a")),  # not DenseVector
        ]
        with pytest.raises(TypeError):
            await client.batch_insert(items=items)

    asyncio.run(run())


# Get


def test_async_get_point_success(client, mock_connection):
    async def run():
        proto_point = Mock()
        proto_point.id.id.value = "point-123"
        proto_point.vector.values = [1, 2, 3]
        proto_point.payload.content_type = ContentType.TEXT.to_proto()
        proto_point.payload.content = "hello"
        proto_point.payload.metadata = {}

        mock_connection.call.return_value = proto_point

        point = await client.get(point_id="point-123")

        assert isinstance(point, Point)
        assert point.id == "point-123"
        assert point.payload.content == "hello"

    asyncio.run(run())


def test_async_get_point_not_found(client, mock_connection):
    async def run():
        mock_connection.call.return_value = None

        result = await client.get(point_id="missing")

        assert result is None

    asyncio.run(run())

def test_async_get_point_preserves_metadata(client, mock_connection):
    async def run():
        mock_connection.call.return_value = vector_db_pb2.Point(
            id=vector_db_pb2.PointID(id=vector_db_pb2.UUID(value="p1")),
            vector=vector_db_pb2.DenseVector(values=[1, 2, 3]),
            payload=vector_db_pb2.Payload(
                content_type=vector_db_pb2.Text,
                content="hello",
                metadata={"age": vector_db_pb2.Value(integer_value=23)},
            ),
        )

        point = await client.get(point_id="p1")
        assert point.payload.metadata == {"age": 23}

    asyncio.run(run())


# Delete


def test_async_delete_success(client, mock_connection):
    async def run():
        mock_connection.call.return_value = None

        await client.delete(point_id="point-123")

        mock_connection.call.assert_awaited_once()

    asyncio.run(run())


# Search


def test_async_search_success(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(
            result_point_ids=[
                Mock(id=Mock(value="p1")),
                Mock(id=Mock(value="p2")),
            ],
            scores=[0.1, 0.2],
        )

        results = await client.search(
            vector=DenseVector([1, 2, 3]),
            similarity=Similarity.COSINE,
            limit=2,
        )

        assert results == [("p1", 0.1), ("p2", 0.2)]

    asyncio.run(run())


def test_async_search_with_query_object(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(
            result_point_ids=[
                Mock(id=Mock(value="p1")),
            ],
            scores=[0.1],
        )

        q = SearchQuery(DenseVector([1, 2, 3]), Similarity.COSINE, 2)
        results = await client.search(query=q)

        assert results == [("p1", 0.1)]

    asyncio.run(run())


def test_async_search_accepts_ef(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(result_point_ids=[], scores=[])

        await client.search(
            vector=DenseVector([1, 2, 3]),
            similarity=Similarity.COSINE,
            limit=2,
            ef=128,
        )

        request = mock_connection.call.call_args.args[1]
        assert request.ef == 128

    asyncio.run(run())


def test_async_search_invalid_vector(client):
    async def run():
        with pytest.raises(TypeError):
            await client.search(
                vector=[1, 2, 3],
                similarity=Similarity.COSINE,
                limit=2,
            )

    asyncio.run(run())

def test_async_search_passes_filter_and_filter_mode(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(result_point_ids=[], scores=[])

        await client.search(
            vector=DenseVector([1, 0, 0]),
            similarity=Similarity.COSINE,
            limit=5,
            filter=Filter.condition("age", FilterOp.GT, 20),
            filter_mode=FilterMode.PRE,
        )

        request = mock_connection.call.call_args.args[1]
        assert request.filter.condition.key == "age"
        assert request.filter.condition.value.integer_value == 20
        assert request.filter_mode == vector_db_pb2.Pre

    asyncio.run(run())


def test_async_search_from_query_carries_filter(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(result_point_ids=[], scores=[])
        query = SearchQuery(
            DenseVector([1, 0, 0]),
            Similarity.EUCLIDEAN,
            3,
            ef=64,
            filter=Filter.condition("city", FilterOp.EQ, "delhi"),
            filter_mode=FilterMode.INLINE,
        )

        await client.search(query=query)

        request = mock_connection.call.call_args.args[1]
        assert request.ef == 64
        assert request.filter.condition.value.string_value == "delhi"
        assert request.filter_mode == vector_db_pb2.Inline

    asyncio.run(run())


# Batch Search


def test_async_batch_search_full_tuple(client, mock_connection):
    async def run():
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
        result = await client.batch_search(queries=queries)
        assert result == [[("p1", 0.5)], [("p2", 0.5)]]

    asyncio.run(run())


def test_async_batch_search_searchquery_objects(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(
            results=[
                Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
            ]
        )
        queries = [
            SearchQuery(DenseVector([1, 2, 3]), Similarity.COSINE, 2),
        ]
        result = await client.batch_search(queries=queries)
        assert result == [[("p1", 0.5)]]

    asyncio.run(run())


def test_async_batch_search_vectors_with_global_params(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(
            results=[
                Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
            ]
        )
        queries = [DenseVector([1, 2, 3])]
        result = await client.batch_search(
            queries=queries,
            similarity=Similarity.MANHATTAN,
            limit=2,
        )
        assert result == [[("p1", 0.5)]]

    asyncio.run(run())


def test_async_batch_search_vector_similarity_with_global_limit(
    client, mock_connection
):
    async def run():
        mock_connection.call.return_value = Mock(
            results=[
                Mock(result_point_ids=[Mock(id=Mock(value="p1"))], scores=[0.5]),
            ]
        )
        queries = [
            (DenseVector([1, 2, 3]), Similarity.COSINE),
        ]
        result = await client.batch_search(
            queries=queries,
            limit=2,
        )
        assert result == [[("p1", 0.5)]]

    asyncio.run(run())


def test_async_batch_search_accepts_ef(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(results=[])

        await client.batch_search(
            queries=[
                (DenseVector([1, 2, 3]), Similarity.COSINE, 2),
                (DenseVector([4, 5, 6]), Similarity.COSINE, 1),
            ],
            ef=256,
        )

        request = mock_connection.call.call_args.args[1]
        assert [query.ef for query in request.queries] == [256, 256]

    asyncio.run(run())


def test_async_batch_search_missing_globals_for_vector(client):
    async def run():
        queries = [DenseVector([1, 2, 3])]
        with pytest.raises(ValueError):
            await client.batch_search(queries=queries)

    asyncio.run(run())

def test_async_batch_search_passes_filters(client, mock_connection):
    async def run():
        mock_connection.call.return_value = Mock(results=[])
        filt = Filter.condition("age", FilterOp.GT, 20)

        await client.batch_search(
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

    asyncio.run(run())


def test_async_batch_search_missing_limit(client):
    async def run():
        queries = [
            (DenseVector([1, 2, 3]), Similarity.COSINE),
        ]
        with pytest.raises(ValueError):
            await client.batch_search(queries=queries)

    asyncio.run(run())


def test_async_batch_search_invalid_format(client):
    async def run():
        queries = ["invalid"]
        with pytest.raises(TypeError):
            await client.batch_search(queries=queries)

    asyncio.run(run())


# Index Payload


def test_async_index_methods(client, mock_connection):
    async def run():
        await client.create_index(field_name="age", field_type=FieldType.INTEGER)
        request = mock_connection.call.call_args.args[1]
        assert request.field_name == "age"
        assert request.field_type == vector_db_pb2.Integer

        mock_connection.call.return_value = Mock(fields=["age", "city"])
        assert await client.list_indexes() == ["age", "city"]
        assert isinstance(
            mock_connection.call.call_args.args[1],
            vector_db_pb2.ListIndexesRequest,
        )

        await client.drop_index(field_name="age")
        assert mock_connection.call.call_args.args[1].field_name == "age"

    asyncio.run(run())


def test_async_invalid_filter_and_index_args(client):
    async def run():
        with pytest.raises(TypeError):
            await client.search(
                vector=DenseVector([1, 0, 0]),
                similarity=Similarity.COSINE,
                limit=1,
                filter="nope",
            )
        with pytest.raises(TypeError):
            await client.create_index(field_name="age", field_type="integer")
        with pytest.raises(TypeError):
            await client.drop_index(field_name=1)

    asyncio.run(run())


# Close / Context Manager


def test_async_close_closes_connection(client, mock_connection):
    async def run():
        await client.close()
        mock_connection.close.assert_awaited_once()

    asyncio.run(run())


def test_async_context_manager_closes_connection(monkeypatch):
    async def run():
        conn = Mock(spec=AsyncGRPCConnection)
        conn.stub = Mock()
        conn.call = AsyncMock()
        conn.close = AsyncMock()
        monkeypatch.setattr("vortexdb.async_client.AsyncGRPCConnection", lambda _: conn)

        async with AsyncVortexDB(
            grpc_url="localhost:50051",
            api_key="secret",
        ) as db:
            assert db is not None

        conn.close.assert_awaited_once()

    asyncio.run(run())
