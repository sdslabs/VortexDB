from dataclasses import FrozenInstanceError

import pytest

from vortexdb.grpc import vector_db_pb2
from vortexdb.models import (
    ContentType,
    DenseVector,
    FieldCondition,
    FieldType,
    Filter,
    FilterMode,
    FilterOp,
    Payload,
    Point,
    Similarity,
    SearchQuery,
)

# DenseVector Tests


def test_dense_vector_valid():
    a = [1, 2.5, 3]
    v = DenseVector(a)
    assert v.values == [1.0, 2.5, 3.0]
    assert all(isinstance(value, float) for value in v.values)


def test_dense_vector_accepts_tuple():
    v = DenseVector((1, 2, 3))
    assert v.values == [1.0, 2.0, 3.0]


def test_dense_vector_accepts_numpy_array():
    numpy = pytest.importorskip("numpy")
    v = DenseVector(numpy.array([1, 2.5, 3], dtype=numpy.float32))
    assert v.values == [1.0, 2.5, 3.0]


def test_dense_vector_accepts_numpy_scalars_in_list():
    numpy = pytest.importorskip("numpy")
    v = DenseVector([numpy.float32(1.5), numpy.float32(2.5)])
    assert v.values == [1.5, 2.5]
    assert all(type(value) is float for value in v.values)


def test_dense_vector_accepts_pytorch_tensor():
    torch = pytest.importorskip("torch")
    v = DenseVector(torch.tensor([1, 2.5, 3]))
    assert v.values == [1.0, 2.5, 3.0]


def test_dense_vector_accepts_tensorflow_tensor():
    tensorflow = pytest.importorskip("tensorflow")
    v = DenseVector(tensorflow.constant([1.0, 2.5, 3.0]))
    assert v.values == [1.0, 2.5, 3.0]


def test_dense_vector_accepts_jax_array():
    jax_numpy = pytest.importorskip("jax.numpy")
    v = DenseVector(jax_numpy.array([1, 2.5, 3]))
    assert v.values == [1.0, 2.5, 3.0]


class _TensorLike:
    def tolist(self):
        return [1, 2.5, 3]


def test_dense_vector_accepts_tensor_with_tolist():
    v = DenseVector(_TensorLike())
    assert v.values == [1.0, 2.5, 3.0]


class _TensorShape:
    rank = 1


class _MaterializedTensor:
    def tolist(self):
        return [1, 2.5, 3]


class _TensorFlowLike:
    shape = _TensorShape()

    def numpy(self):
        return _MaterializedTensor()


def test_dense_vector_accepts_tensor_with_numpy_conversion():
    v = DenseVector(_TensorFlowLike())
    assert v.values == [1.0, 2.5, 3.0]


class _JaxLike:
    ndim = 1

    def __array__(self):
        numpy = pytest.importorskip("numpy")
        return numpy.array([1, 2.5, 3])


def test_dense_vector_accepts_tensor_with_array_protocol():
    v = DenseVector(_JaxLike())
    assert v.values == [1.0, 2.5, 3.0]


def test_dense_vector_rejects_empty():
    with pytest.raises(ValueError):
        DenseVector([])


def test_dense_vector_rejects_non_numeric():
    with pytest.raises(TypeError):
        DenseVector([1, "a", 3])


@pytest.mark.parametrize("values", [[[1, 2], [3, 4]], [[1, 2, 3]]])
def test_dense_vector_rejects_nested_sequences(values):
    with pytest.raises(ValueError, match="one-dimensional"):
        DenseVector(values)


def test_dense_vector_rejects_multidimensional_array():
    numpy = pytest.importorskip("numpy")
    with pytest.raises(ValueError, match="one-dimensional"):
        DenseVector(numpy.array([[1, 2], [3, 4]]))


def test_dense_vector_rejects_scalar_array():
    numpy = pytest.importorskip("numpy")
    with pytest.raises(ValueError, match="one-dimensional"):
        DenseVector(numpy.array(1.0))


class _MatrixLike:
    ndim = 2

    def tolist(self):
        return [[1, 2], [3, 4]]


def test_dense_vector_rejects_multidimensional_tensor_like_value():
    with pytest.raises(ValueError, match="one-dimensional"):
        DenseVector(_MatrixLike())


def test_dense_vector_is_frozen():
    v = DenseVector([1, 2, 3])
    with pytest.raises(FrozenInstanceError):
        v.values = [4, 5, 6]


def test_dense_vector_to_proto():
    v = DenseVector([1, 2, 3])
    proto = v.to_proto()
    assert list(proto.values) == [1.0, 2.0, 3.0]


def test_dense_vector_to_numpy():
    numpy = pytest.importorskip("numpy")
    result = DenseVector([1, 2.5, 3]).to_numpy()
    assert isinstance(result, numpy.ndarray)
    assert result.ndim == 1
    assert numpy.issubdtype(result.dtype, numpy.floating)
    assert result.tolist() == [1.0, 2.5, 3.0]


def test_dense_vector_to_torch():
    torch = pytest.importorskip("torch")
    result = DenseVector([1, 2.5, 3]).to_torch()
    assert isinstance(result, torch.Tensor)
    assert result.ndim == 1
    assert result.dtype.is_floating_point
    assert result.tolist() == [1.0, 2.5, 3.0]


def test_dense_vector_to_tensorflow():
    tensorflow = pytest.importorskip("tensorflow")
    result = DenseVector([1, 2.5, 3]).to_tensorflow()
    assert tensorflow.is_tensor(result)
    assert result.shape.rank == 1
    assert result.dtype.is_floating
    assert result.numpy().tolist() == [1.0, 2.5, 3.0]


def test_dense_vector_to_jax():
    jax_numpy = pytest.importorskip("jax.numpy")
    result = DenseVector([1, 2.5, 3]).to_jax()
    assert result.ndim == 1
    assert jax_numpy.issubdtype(result.dtype, jax_numpy.floating)
    assert result.tolist() == [1.0, 2.5, 3.0]


# Similarity Test


def test_similarity_to_proto():
    assert Similarity.EUCLIDEAN.to_proto() == vector_db_pb2.Euclidean
    assert Similarity.MANHATTAN.to_proto() == vector_db_pb2.Manhattan
    assert Similarity.HAMMING.to_proto() == vector_db_pb2.Hamming
    assert Similarity.COSINE.to_proto() == vector_db_pb2.Cosine


# ContentType Tests


def test_content_type_to_proto():
    assert ContentType.TEXT.to_proto() == vector_db_pb2.Text
    assert ContentType.IMAGE.to_proto() == vector_db_pb2.Image


def test_content_type_from_proto():
    assert ContentType.from_proto(vector_db_pb2.Text) == ContentType.TEXT
    assert ContentType.from_proto(vector_db_pb2.Image) == ContentType.IMAGE


def test_content_type_from_proto_invalid():
    with pytest.raises(KeyError):
        ContentType.from_proto(100)


# Payload Tests


def test_payload_text_factory():
    p = Payload.text("hello")
    assert p.content_type == ContentType.TEXT
    assert p.content == "hello"


def test_payload_image_factory():
    p = Payload.image("img_data")
    assert p.content_type == ContentType.IMAGE
    assert p.content == "img_data"


def test_payload_to_proto():
    p = Payload.text("hello")
    proto = p.to_proto()
    assert proto.content == "hello"
    assert proto.content_type == vector_db_pb2.Text


def test_payload_rejects_invalid_content_type():
    with pytest.raises(TypeError):
        Payload("text", "hello")

def test_payload_metadata_defaults_to_empty_dict():
    assert Payload.text("hello").metadata == {}
    assert Payload.image("img").metadata == {}


def test_payload_metadata_is_copied_and_validated():
    source = {"age": 23}
    payload = Payload.text("hello", source)
    source["age"] = 99
    assert payload.metadata == {"age": 23}

    with pytest.raises(TypeError):
        Payload.text("hello", ["not", "a", "dict"])


def test_payload_metadata_encodes_all_value_kinds():
    payload = Payload.text(
        "hello",
        {
            "none": None,
            "yes": True,
            "no": False,
            "int": -5,
            "big_uint": 2**63,
            "max_uint": 2**64 - 1,
            "float": 1.5,
            "text": "x",
            "list": [1, "two", False, None],
            "nested": {"age": 30, "tags": ["a"]},
        },
    )

    meta = payload.to_proto().metadata

    assert meta["none"].WhichOneof("kind") == "null_value"
    assert meta["yes"].WhichOneof("kind") == "bool_value"
    assert meta["yes"].bool_value is True
    assert meta["no"].bool_value is False
    assert meta["int"].integer_value == -5
    assert meta["big_uint"].WhichOneof("kind") == "uint_value"
    assert meta["big_uint"].uint_value == 2**63
    assert meta["max_uint"].uint_value == 2**64 - 1
    assert meta["float"].double_value == 1.5
    assert meta["text"].string_value == "x"

    values = meta["list"].list_value.values
    assert [v.WhichOneof("kind") for v in values] == [
        "integer_value",
        "string_value",
        "bool_value",
        "null_value",
    ]

    nested = meta["nested"].struct_value.fields
    assert nested["age"].integer_value == 30
    assert nested["tags"].list_value.values[0].string_value == "a"

def test_payload_metadata_distinguishes_bool_int_and_float():
    proto = Payload.text("x", {"flag": True, "i": 3, "f": 3.0}).to_proto()
    assert proto.metadata["flag"].WhichOneof("kind") == "bool_value"
    assert proto.metadata["i"].WhichOneof("kind") == "integer_value"
    assert proto.metadata["f"].WhichOneof("kind") == "double_value"


@pytest.mark.parametrize("value", [-(2**63) - 1, 2**64])
def test_payload_metadata_rejects_out_of_range_integers(value):
    with pytest.raises(ValueError):
        Payload.text("x", {"n": value}).to_proto()


@pytest.mark.parametrize("value", [{1, 2}, object(), b"bytes"])
def test_payload_metadata_rejects_unsupported_types(value):
    with pytest.raises(TypeError):
        Payload.text("x", {"n": value}).to_proto()


def test_payload_metadata_roundtrip_via_proto():
    metadata = {
        "none": None,
        "flag": True,
        "small": -7,
        "big": 2**63 + 1,
        "float": 2.5,
        "text": "delhi",
        "list": [1, "a", {"k": False}],
        "nested": {"age": 23},
    }
    payload = Payload.text("hello", metadata)
    restored = Payload.from_proto(payload.to_proto())
    assert restored == payload
    assert restored.metadata == metadata



# Point Test


def test_point_from_proto():
    proto = vector_db_pb2.Point(
        id=vector_db_pb2.PointID(id=vector_db_pb2.UUID(value="point-123")),
        vector=vector_db_pb2.DenseVector(values=[1, 2, 3]),
        payload=vector_db_pb2.Payload(content_type=vector_db_pb2.Text, content="hello"),
    )

    point = Point.from_proto(proto)

    assert point.id == "point-123"
    assert point.vector.values == [1.0, 2.0, 3.0]
    assert point.payload.content_type == ContentType.TEXT
    assert point.payload.content == "hello"


def test_point_from_proto_without_payload():
    proto = vector_db_pb2.Point(
        id=vector_db_pb2.PointID(id=vector_db_pb2.UUID(value="p1")),
        vector=vector_db_pb2.DenseVector(values=[1, 2, 3]),
        payload=None,
    )

    point = Point.from_proto(proto)
    assert point.payload.content == ""

def test_point_from_proto_preserves_metadata():
    proto = vector_db_pb2.Point(
        id=vector_db_pb2.PointID(id=vector_db_pb2.UUID(value="p1")),
        vector=vector_db_pb2.DenseVector(values=[1, 2, 3]),
        payload=vector_db_pb2.Payload(
            content_type=vector_db_pb2.Text,
            content="hello",
            metadata={
                "age": vector_db_pb2.Value(integer_value=23),
                "big": vector_db_pb2.Value(uint_value=2**64 - 1),
            },
        ),
    )
    point = Point.from_proto(proto)
    assert point.payload.metadata == {"age": 23, "big": 2**64 - 1}

def test_filter_op_to_proto():
    mapping = {
        FilterOp.EQ: vector_db_pb2.Eq,
        FilterOp.NEQ: vector_db_pb2.Neq,
        FilterOp.LT: vector_db_pb2.Lt,
        FilterOp.LEQ: vector_db_pb2.Leq,
        FilterOp.GT: vector_db_pb2.Gt,
        FilterOp.GTEQ: vector_db_pb2.Gteq,
        FilterOp.IN: vector_db_pb2.In,
        FilterOp.EXISTS: vector_db_pb2.Exists,
        FilterOp.NOT_EXISTS: vector_db_pb2.NotExists,
    }
    for op, expected in mapping.items():
        assert op.to_proto() == expected


def test_filter_mode_to_proto():
    mapping = {
        FilterMode.NO_FILTER: vector_db_pb2.NoFilter,
        FilterMode.POST: vector_db_pb2.Post,
        FilterMode.PRE: vector_db_pb2.Pre,
        FilterMode.INLINE: vector_db_pb2.Inline,
    }
    for mode, expected in mapping.items():
        assert mode.to_proto() == expected


def test_field_type_to_proto():
    mapping = {
        FieldType.KEYWORD: vector_db_pb2.Keyword,
        FieldType.INTEGER: vector_db_pb2.Integer,
        FieldType.FLOAT: vector_db_pb2.Float,
        FieldType.BOOL: vector_db_pb2.Bool,
    }
    for field_type, expected in mapping.items():
        assert field_type.to_proto() == expected

def test_field_condition_to_proto():
    proto = FieldCondition(key="age", op=FilterOp.GT, value=20).to_proto()
    assert proto.key == "age"
    assert proto.op == vector_db_pb2.Gt
    assert proto.value.integer_value == 20


def test_field_condition_exists_has_no_value():
    proto = FieldCondition(key="age", op=FilterOp.EXISTS).to_proto()
    assert proto.key == "age"
    assert not proto.HasField("value")


def test_field_condition_validation():
    with pytest.raises(ValueError):
        FieldCondition(key="age", op=FilterOp.EXISTS, value=20)
    with pytest.raises(TypeError):
        FieldCondition(key="age", op="gt", value=20)


def test_filter_condition_and_combinators_to_proto():
    proto_cond = Filter.condition("age", FilterOp.GT, 20).to_proto()
    assert proto_cond.WhichOneof("filter_type") == "condition"
    assert proto_cond.condition.key == "age"
    assert proto_cond.condition.value.integer_value == 20

    a = Filter.condition("age", FilterOp.GT, 20)
    b = Filter.condition("city", FilterOp.EQ, "delhi")

    for constructor, name in [
        (Filter.and_, "and"),
        (Filter.or_, "or"),
        (Filter.xor_, "xor"),
    ]:
        proto = constructor(a, b).to_proto()
        assert proto.WhichOneof("filter_type") == name
        filters = getattr(proto, name).filters
        assert len(filters) == 2
        assert filters[0].WhichOneof("filter_type") == "condition"

    proto_not = Filter.not_(a).to_proto()
    assert proto_not.WhichOneof("filter_type") == "not"
    assert getattr(proto_not, "not").condition.key == "age"


def test_filter_validation_errors():
    with pytest.raises(ValueError):
        Filter("bogus", None)
    with pytest.raises(TypeError):
        Filter("condition", "not a field condition")
    with pytest.raises(TypeError):
        Filter("and", (Filter.condition("a", FilterOp.EXISTS), "x"))
    with pytest.raises(TypeError):
        Filter("not", FieldCondition("a", FilterOp.EXISTS))

def test_search_query_to_proto_without_filter():
    proto = SearchQuery(DenseVector([1, 2, 3]), Similarity.COSINE, 5).to_proto()
    assert proto.limit == 5
    assert proto.similarity == vector_db_pb2.Cosine
    assert not proto.HasField("filter")
    assert proto.filter_mode == vector_db_pb2.NoFilter
    assert proto.ef == 0


def test_search_query_to_proto_with_filter_and_mode():
    query = SearchQuery(
        DenseVector([1, 2, 3]),
        Similarity.EUCLIDEAN,
        2,
        ef=64,
        filter=Filter.condition("age", FilterOp.LEQ, 30),
        filter_mode=FilterMode.PRE,
    )
    proto = query.to_proto()
    assert proto.ef == 64
    assert proto.filter.condition.key == "age"
    assert proto.filter.condition.op == vector_db_pb2.Leq
    assert proto.filter.condition.value.integer_value == 30
    assert proto.filter_mode == vector_db_pb2.Pre

