import pytest

from vortexdb import protoutils as proto
from vortexdb.grpc import vector_db_pb2
from vortexdb.models import (
    DenseVector,
    FieldType,
    Filter,
    FilterMode,
    FilterOp,
    Payload,
    SearchQuery,
    Similarity,
)


def test_build_insert_request_carries_metadata():
    request = proto.build_insert_request(
        vector=DenseVector([1, 2, 3]),
        payload=Payload.text("hello", {"age": 23}),
    )
    assert list(request.vector.values) == [1.0, 2.0, 3.0]
    assert request.payload.content == "hello"
    assert request.payload.metadata["age"].integer_value == 23


def test_build_search_request_with_filter_and_mode():
    request = proto.build_search_request(
        vector=DenseVector([1, 0, 0]),
        similarity=Similarity.COSINE,
        limit=10,
        ef=128,
        filter=Filter.condition("age", FilterOp.GT, 20),
        filter_mode=FilterMode.PRE,
    )
    assert request.limit == 10
    assert request.ef == 128
    assert request.filter.condition.key == "age"
    assert request.filter.condition.op == vector_db_pb2.Gt
    assert request.filter.condition.value.integer_value == 20
    assert request.filter_mode == vector_db_pb2.Pre

def test_build_search_request_without_filter():
    request = proto.build_search_request(
        vector=DenseVector([1, 0, 0]),
        similarity=Similarity.COSINE,
        limit=5,
    )
    assert not request.HasField("filter")
    assert request.filter_mode == vector_db_pb2.NoFilter


def test_build_create_index_request():
    request = proto.build_create_index_request(
        field_name="age", field_type=FieldType.INTEGER
    )
    assert request.field_name == "age"
    assert request.field_type == vector_db_pb2.Integer


def test_build_list_indexes_request():
    assert isinstance(
        proto.build_list_indexes_request(), vector_db_pb2.ListIndexesRequest
    )


def test_build_drop_index_request():
    assert proto.build_drop_index_request(field_name="age").field_name == "age"


def test_normalize_batch_queries_defaults_and_globals():
    v1, v2, v3 = DenseVector([1, 0, 0]), DenseVector([0, 1, 0]), DenseVector([0, 0, 1])
    filt = Filter.condition("age", FilterOp.GT, 20)

    queries = proto.normalize_batch_queries(
        queries=[
            v1,
            (v2, Similarity.EUCLIDEAN),
            (v3, Similarity.COSINE, 3, filt, FilterMode.INLINE),
        ],
        similarity=Similarity.COSINE,
        limit=2,
        filter_mode=FilterMode.POST,
    )

    assert [q.limit for q in queries] == [2, 2, 3]
    assert [q.similarity for q in queries] == [
        Similarity.COSINE,
        Similarity.EUCLIDEAN,
        Similarity.COSINE,
    ]
    assert [q.filter_mode for q in queries] == [
        FilterMode.POST,
        FilterMode.POST,
        FilterMode.INLINE,
    ]
    assert queries[0].filter is None
    assert queries[1].filter is None
    assert queries[2].filter == filt

def test_normalize_batch_queries_searchquery_passthrough():
    filt = Filter.condition("age", FilterOp.EQ, 23)
    sq = SearchQuery(
        DenseVector([1, 0, 0]),
        Similarity.COSINE,
        4,
        ef=32,
        filter=filt,
        filter_mode=FilterMode.PRE,
    )
    normalized = proto.normalize_batch_queries(queries=[sq])
    assert normalized == [sq]
    assert normalized[0].filter is filt
    assert normalized[0].filter_mode is FilterMode.PRE


def test_normalize_batch_queries_global_filter_applied():
    filt = Filter.condition("city", FilterOp.EQ, "delhi")
    normalized = proto.normalize_batch_queries(
        queries=[(DenseVector([1, 0, 0]), Similarity.COSINE, 1)],
        filter=filt,
        filter_mode=FilterMode.INLINE,
    )
    assert normalized[0].filter is filt
    assert normalized[0].filter_mode is FilterMode.INLINE


def test_normalize_batch_queries_validation_errors():
    with pytest.raises(TypeError):
        proto.normalize_batch_queries(queries="bad")
    with pytest.raises(ValueError):
        proto.normalize_batch_queries(queries=[])
    with pytest.raises(ValueError):
        proto.normalize_batch_queries(queries=[DenseVector([1, 0, 0])])
    with pytest.raises(TypeError):
        proto.normalize_batch_queries(queries=["invalid"])
    with pytest.raises(TypeError):
        proto.normalize_batch_queries(
            queries=[DenseVector([1, 0, 0])],
            similarity=Similarity.COSINE,
            limit=2,
            filter="not-a-filter",
        )
    with pytest.raises(TypeError):
        proto.normalize_batch_queries(
            queries=[DenseVector([1, 0, 0])],
            similarity=Similarity.COSINE,
            limit=2,
            filter_mode="post",
        )

def test_build_batch_search_request_applies_ef_and_filters():
    filt = Filter.condition("age", FilterOp.GT, 20)
    queries = [
        SearchQuery(
            DenseVector([1, 0, 0]),
            Similarity.COSINE,
            1,
            filter=filt,
            filter_mode=FilterMode.PRE,
        ),
        SearchQuery(DenseVector([0, 1, 0]), Similarity.COSINE, 2),
    ]
    request = proto.build_batch_search_request(queries=queries, ef=256)
    assert len(request.queries) == 2
    assert request.queries[0].filter.condition.key == "age"
    assert request.queries[0].filter_mode == vector_db_pb2.Pre
    assert request.queries[1].filter_mode == vector_db_pb2.NoFilter
    assert [q.ef for q in request.queries] == [256, 256]
