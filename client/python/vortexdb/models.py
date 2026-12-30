from dataclasses import dataclass, field
from enum import Enum
from numbers import Real
from typing import Any

from vortexdb.grpc import vector_db_pb2

# I found this to be a good idea, because
# 1. readability
# 2. will help in HTTP client
# 3. transport conversion at the very end, won't break if proto enum changes


class Similarity(Enum):
    EUCLIDEAN = "euclidean"
    MANHATTAN = "manhattan"
    HAMMING = "hamming"
    COSINE = "cosine"

    def to_proto(self) -> int:
        return {
            Similarity.EUCLIDEAN: vector_db_pb2.Euclidean,
            Similarity.MANHATTAN: vector_db_pb2.Manhattan,
            Similarity.HAMMING: vector_db_pb2.Hamming,
            Similarity.COSINE: vector_db_pb2.Cosine,
        }[self]


class ContentType(Enum):
    TEXT = "text"
    IMAGE = "image"

    def to_proto(self) -> int:
        return {
            ContentType.TEXT: vector_db_pb2.Text,
            ContentType.IMAGE: vector_db_pb2.Image,
        }[self]

    @staticmethod
    def from_proto(value: int) -> "ContentType":
        return {
            vector_db_pb2.Text: ContentType.TEXT,
            vector_db_pb2.Image: ContentType.IMAGE,
        }[value]

class FilterOp(Enum):
    EQ = "eq"
    NEQ = "neq"
    LT = "lt"
    LEQ = "leq"
    GT = "gt"
    GTEQ = "gteq"
    IN = "in"
    EXISTS = "exists"
    NOT_EXISTS = "not_exists"

    def to_proto(self) -> int:
        return {
            FilterOp.EQ: vector_db_pb2.Eq,
            FilterOp.NEQ: vector_db_pb2.Neq,
            FilterOp.LT: vector_db_pb2.Lt,
            FilterOp.LEQ: vector_db_pb2.Leq,
            FilterOp.GT: vector_db_pb2.Gt,
            FilterOp.GTEQ: vector_db_pb2.Gteq,
            FilterOp.IN: vector_db_pb2.In,
            FilterOp.EXISTS: vector_db_pb2.Exists,
            FilterOp.NOT_EXISTS: vector_db_pb2.NotExists,
        }[self]


class FilterMode(Enum):
    NO_FILTER = "no_filter"
    POST = "post"
    PRE = "pre"
    INLINE = "inline"

    def to_proto(self) -> int:
        return {
            FilterMode.NO_FILTER: vector_db_pb2.NoFilter,
            FilterMode.POST: vector_db_pb2.Post,
            FilterMode.PRE: vector_db_pb2.Pre,
            FilterMode.INLINE: vector_db_pb2.Inline,
        }[self]


class FieldType(Enum):
    KEYWORD = "keyword"
    INTEGER = "integer"
    FLOAT = "float"
    BOOL = "bool"

    def to_proto(self) -> int:
        return {
            FieldType.KEYWORD: vector_db_pb2.Keyword,
            FieldType.INTEGER: vector_db_pb2.Integer,
            FieldType.FLOAT: vector_db_pb2.Float,
            FieldType.BOOL: vector_db_pb2.Bool,
        }[self]


@dataclass(frozen=True)
class DenseVector:
    values: list[float]

    def __post_init__(self):
        if isinstance(self.values, (list, tuple)):
            normalized_values = list(self.values)
        else:
            normalized_values = self._array_like_to_list(self.values)

        if not normalized_values:
            raise ValueError("DenseVector cannot be empty")

        if any(isinstance(value, (list, tuple)) for value in normalized_values):
            raise ValueError("DenseVector expects a one-dimensional vector")

        for v in normalized_values:
            if not isinstance(v, Real):
                raise TypeError("DenseVector values must be numeric (int or float)")

        object.__setattr__(self, "values", [float(v) for v in normalized_values])

    @staticmethod
    def _array_like_to_list(values: Any) -> list[Any]:
        shape = getattr(values, "shape", None)
        rank = getattr(values, "ndim", None)

        if rank is None and shape is not None:
            rank = getattr(shape, "rank", None)
            if rank is None:
                try:
                    rank = len(shape)
                except (TypeError, ValueError):
                    pass

        if rank is not None and rank != 1:
            raise ValueError("DenseVector expects a one-dimensional vector")

        to_list = getattr(values, "tolist", None)
        if callable(to_list):
            converted = to_list()
        else:
            to_numpy = getattr(values, "numpy", None)
            if callable(to_numpy):
                converted = to_numpy()
            else:
                to_array = getattr(values, "__array__", None)
                if not callable(to_array):
                    raise TypeError("DenseVector could not convert the array or tensor")
                converted = to_array()

            converted_to_list = getattr(converted, "tolist", None)
            if not callable(converted_to_list):
                raise TypeError("DenseVector could not convert the array or tensor")
            converted = converted_to_list()

        if not isinstance(converted, list):
            raise TypeError("DenseVector could not convert the array or tensor")
        return converted

    def to_proto(self) -> vector_db_pb2.DenseVector:
        return vector_db_pb2.DenseVector(values=self.values)

    def to_list(self) -> list[float]:
        return list(self.values)

    # Keep framework dependencies optional by importing only when conversion is requested.
    def to_numpy(self) -> Any:
        try:
            import numpy
        except ImportError as error:
            raise ImportError(
                "NumPy is required to convert DenseVector to an array"
            ) from error
        return numpy.asarray(self.values, dtype=float)

    def to_torch(self) -> Any:
        try:
            import torch
        except ImportError as error:
            raise ImportError(
                "PyTorch is required to convert DenseVector to a tensor"
            ) from error
        return torch.tensor(self.values)

    def to_tensorflow(self) -> Any:
        try:
            import tensorflow
        except ImportError as error:
            raise ImportError(
                "TensorFlow is required to convert DenseVector to a tensor"
            ) from error
        return tensorflow.convert_to_tensor(self.values)

    def to_jax(self) -> Any:
        try:
            import jax.numpy
        except ImportError as error:
            raise ImportError(
                "JAX is required to convert DenseVector to an array"
            ) from error
        return jax.numpy.asarray(self.values)


# & Helper Function for Batch of DenseVectors
def to_dense_vectors(arr):
    return [DenseVector(x) for x in arr]

_I64_MIN = -(2**63)
_I64_MAX = 2**63 - 1
_U64_MAX = 2**64 - 1

def _value_to_proto(value: Any) -> vector_db_pb2.Value:
    if value is None:
        return vector_db_pb2.Value(null_value=False)
    if isinstance(value, bool):
        return vector_db_pb2.Value(bool_value=value)
    if isinstance(value, int):
        if _I64_MIN <= value <= _I64_MAX:
            return vector_db_pb2.Value(integer_value=value)
        if 0 <= value <= _U64_MAX:
            return vector_db_pb2.Value(uint_value=value)
        raise ValueError(f"Integer {value} is outside int64/uint64 range")
    if isinstance(value, float):
        return vector_db_pb2.Value(double_value=value)
    if isinstance(value, str):
        return vector_db_pb2.Value(string_value=value)
    if isinstance(value, (list, tuple)):
        proto_list = vector_db_pb2.ListValue()
        proto_list.values.extend(_value_to_proto(item) for item in value)
        return vector_db_pb2.Value(list_value=proto_list)
    if isinstance(value, dict):
        proto_struct = vector_db_pb2.Struct()
        for key, item in value.items():
            if not isinstance(key, str):
                raise TypeError("metadata object keys must be strings")
            proto_struct.fields[key].CopyFrom(_value_to_proto(item))
        return vector_db_pb2.Value(struct_value=proto_struct)
    raise TypeError(f"Unsupported metadata value type: {type(value).__name__}")

def _value_from_proto(value: vector_db_pb2.Value) -> Any:
    kind = value.WhichOneof("kind")
    if kind is None or kind == "null_value":
        return None
    if kind == "bool_value":
        return value.bool_value
    if kind == "integer_value":
        return value.integer_value
    if kind == "uint_value":
        return value.uint_value
    if kind == "double_value":
        return value.double_value
    if kind == "string_value":
        return value.string_value
    if kind == "list_value":
        return [_value_from_proto(item) for item in value.list_value.values]
    if kind == "struct_value":
        return {
            key: _value_from_proto(item)
            for key, item in value.struct_value.fields.items()
        }
    raise ValueError(f"Unknown metadata value kind: {kind}")

@dataclass(frozen=True)
class FieldCondition:
    key: str
    op: FilterOp
    value: Any = None

    def __post_init__(self):
        if not isinstance(self.key, str):
            raise TypeError("key must be a string")
        if not isinstance(self.op, FilterOp):
            raise TypeError("op must be a FilterOp enum")
        if self.op in (FilterOp.EXISTS, FilterOp.NOT_EXISTS) and self.value is not None:
            raise ValueError(f"{self.op.name} conditions must not carry a value")

    def to_proto(self) -> vector_db_pb2.FieldCondition:
        proto = vector_db_pb2.FieldCondition(
            key=self.key,
            op=self.op.to_proto(),
        )
        if self.value is not None:
            proto.value.CopyFrom(_value_to_proto(self.value))
        return proto

@dataclass(frozen=True)
class Filter:
    """Payload filter node; build with the static constructors."""

    kind: str
    payload: Any

    def __post_init__(self):
        if self.kind not in ("condition", "and", "or", "xor", "not"):
            raise ValueError(f"Unknown filter kind: {self.kind}")
        if self.kind == "condition":
            if not isinstance(self.payload, FieldCondition):
                raise TypeError("condition filter requires a FieldCondition")
        elif self.kind == "not":
            if not isinstance(self.payload, Filter):
                raise TypeError("not filter requires a Filter")
        elif not isinstance(self.payload, tuple) or not all(
            isinstance(child, Filter) for child in self.payload
        ):
            raise TypeError(f"{self.kind} filter requires a tuple of Filters")

    @staticmethod
    def condition(key: str, op: FilterOp, value: Any = None) -> "Filter":
        return Filter("condition", FieldCondition(key, op, value))

    @staticmethod
    def and_(*filters: "Filter") -> "Filter":
        return Filter("and", tuple(filters))

    @staticmethod
    def or_(*filters: "Filter") -> "Filter":
        return Filter("or", tuple(filters))

    @staticmethod
    def xor_(*filters: "Filter") -> "Filter":
        return Filter("xor", tuple(filters))

    @staticmethod
    def not_(inner: "Filter") -> "Filter":
        return Filter("not", inner)

    def to_proto(self) -> vector_db_pb2.Filter:
        proto = vector_db_pb2.Filter()
        if self.kind == "condition":
            proto.condition.CopyFrom(self.payload.to_proto())
        elif self.kind in ("and", "or", "xor"):
            proto_list = vector_db_pb2.FilterList()
            proto_list.filters.extend(child.to_proto() for child in self.payload)
            getattr(proto, self.kind).CopyFrom(proto_list)
        elif self.kind == "not":
            getattr(proto, "not").CopyFrom(self.payload.to_proto())
        return proto


@dataclass(frozen=True)
class Payload:
    content_type: ContentType
    content: str
    metadata: dict[str, Any] = field(default_factory=dict)

    @staticmethod
    def text(content: str, metadata: dict[str, Any] | None = None) -> "Payload":
        return Payload(ContentType.TEXT, content, metadata or {})

    @staticmethod
    def image(content: str, metadata: dict[str, Any] | None = None) -> "Payload":
        return Payload(ContentType.IMAGE, content, metadata or {})

    @staticmethod
    def from_proto(proto: vector_db_pb2.Payload) -> "Payload":
        return Payload(
            content_type=ContentType.from_proto(proto.content_type),
            content=proto.content,
            metadata={
                key: _value_from_proto(value)
                for key, value in proto.metadata.items()
            },
        )

    def __post_init__(self):
        if not isinstance(self.content_type, ContentType):
            raise TypeError("content_type must be ContentType enum")
        if not isinstance(self.metadata, dict):
            raise TypeError("metadata must be a dict")
        object.__setattr__(self, "metadata", dict(self.metadata))

    def to_proto(self) -> vector_db_pb2.Payload:
        proto = vector_db_pb2.Payload(
            content_type=self.content_type.to_proto(),
            content=self.content,
        )
        for key, value in self.metadata.items():
            proto.metadata[key].CopyFrom(_value_to_proto(value))
        return proto


@dataclass(frozen=True)
class Point:
    id: str
    vector: DenseVector
    payload: Payload

    @staticmethod
    def from_proto(proto: vector_db_pb2.Point) -> "Point":
        payload = proto.payload
        payload_obj = (
            Payload.from_proto(payload) if payload is not None else Payload.text("")
        )
        return Point(
            id=proto.id.id.value,
            vector=DenseVector(list(proto.vector.values)),
            payload=payload_obj,
        )


    def pretty(self) -> str:
        return (
            f"\nPoint:\n id = {self.id},\n"
            f" vector_dim = {len(self.vector.values)},\n"
            f" vector = {self.vector},\n"
            f" payload_type = {self.payload.content_type.name},\n"
            f" payload = '{self.payload.content}'"
        )


# I added this because using tuples will get messy if we increase fields in a search query
@dataclass(frozen=True)
class SearchQuery:
    vector: DenseVector
    similarity: Similarity
    limit: int
    ef: int | None = None
    filter: Filter | None = None
    filter_mode: FilterMode = FilterMode.NO_FILTER

    def to_proto(self) -> vector_db_pb2.SearchRequest:
        request = vector_db_pb2.SearchRequest(
            query_vector=self.vector.to_proto(),
            similarity=self.similarity.to_proto(),
            limit=self.limit,
            ef=self.ef or 0,
            filter_mode=self.filter_mode.to_proto(),
        )
        if self.filter is not None:
            request.filter.CopyFrom(self.filter.to_proto())
        return request


