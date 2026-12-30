from typing import List, Tuple

from vortexdb.connection import GRPCConnection
from vortexdb.config import VortexDBConfig
from vortexdb.models import (
    DenseVector,
    FieldType,
    Filter,
    FilterMode,
    Payload,
    Point,
    Similarity,
    SearchQuery,
)

from vortexdb import protoutils as proto


class VortexDB:
    """High-level Python client for VortexDB"""

    def __init__(
        self,
        *,
        grpc_url: str | None = None,
        api_key: str | None = None,
        timeout: float | None = None,
    ):
        # Config order followed - args -> env vars -> defaults
        self._config = VortexDBConfig.from_env(
            grpc_url=grpc_url,
            api_key=api_key,
            timeout=timeout,
        )

        self._conn = GRPCConnection(self._config)

    # The basic operations

    def insert(self, *, vector: DenseVector, payload: Payload) -> str:
        """
        Insert a vector with payload.
        Returns: point_id (str)
        """
        self._validate_dense_vector(vector)

        request = proto.build_insert_request(
            vector=vector,
            payload=payload,
        )

        response = self._conn.call(
            self._conn.stub.InsertVector,
            request,
        )

        return response.id.value

    def batch_insert(self, *, items: list[tuple[DenseVector, Payload]]) -> list[str]:
        """
        Insert multiple vectors.
        Returns: list of point_id (str)
        """
        request = proto.build_batch_insert_request(items=items)

        response = self._conn.call(
            self._conn.stub.InsertVectorsBatch,
            request,
        )
        return [pid.id.value for pid in response.ids]

    def get(self, *, point_id: str) -> Point | None:
        """
        Retrieve a point by ID.
        """
        request = proto.build_point_id_request(point_id)

        response = self._conn.call(
            self._conn.stub.GetPoint,
            request,
        )

        if response is None:
            return None

        return Point.from_proto(response)

    def delete(self, *, point_id: str) -> None:
        """
        Delete a point by ID.
        """
        request = proto.build_point_id_request(point_id)

        self._conn.call(
            self._conn.stub.DeletePoint,
            request,
        )

    def search(
        self,
        *,
        vector: DenseVector | None = None,
        similarity: Similarity | None = None,
        limit: int | None = None,
        query: SearchQuery | None = None,
        ef: int | None = None,
        filter: Filter | None = None,
        filter_mode: FilterMode | None = None,
    ) -> List[Tuple[str, float]]:
        """
        Search for nearest neighbors.
        Returns: List of (point ID, score) tuples
        """
        if query is not None:
            if not isinstance(query, SearchQuery):
                raise TypeError("query must be a SearchQuery")
            vector = query.vector
            similarity = query.similarity
            limit = query.limit
            if ef is None:
                ef = query.ef
            if filter is None:
                filter = query.filter
            if filter_mode is None:
                filter_mode = query.filter_mode
        else:
            self._validate_dense_vector(vector)
            if not isinstance(similarity, Similarity):
                raise TypeError("similarity must be a Similarity enum")
            if not isinstance(limit, int):
                raise TypeError("limit must be an int")

        if filter is not None and not isinstance(filter, Filter):
            raise TypeError("filter must be a Filter")
        if filter_mode is not None and not isinstance(filter_mode, FilterMode):
            raise TypeError("filter_mode must be a FilterMode")

        request = proto.build_search_request(
            vector=vector,
            similarity=similarity,
            limit=limit,
            ef=ef,
            filter=filter,
            filter_mode=filter_mode,
        )
        response = self._conn.call(self._conn.stub.SearchPoints, request)
        return [
            (pid.id.value, score)
            for pid, score in zip(response.result_point_ids, response.scores)
        ]


    def batch_search(
        self,
        *,
        queries,
        similarity: Similarity | None = None,
        limit: int | None = None,
        ef: int | None = None,
        filter: Filter | None = None,
        filter_mode: FilterMode | None = None,
    ) -> List[List[Tuple[str, float]]]:
        normalized = proto.normalize_batch_queries(
            queries=queries,
            similarity=similarity,
            limit=limit,
            filter=filter,
            filter_mode=filter_mode,
        )
        request = proto.build_batch_search_request(queries=normalized, ef=ef)
        response = self._conn.call(self._conn.stub.SearchPointsBatch, request)
        return [
            [
                (pid.id.value, score)
                for pid, score in zip(result.result_point_ids, result.scores)
            ]
            for result in response.results
        ]

    def create_index(self, *, field_name: str, field_type: FieldType) -> None:
        """Create a payload index for `field_name` with the given FieldType."""
        if not isinstance(field_name, str):
            raise TypeError("field_name must be a str")
        if not isinstance(field_type, FieldType):
            raise TypeError("field_type must be a FieldType enum")
        request = proto.build_create_index_request(
            field_name=field_name,
            field_type=field_type,
        )
        self._conn.call(self._conn.stub.CreateIndex, request)

    def list_indexes(self) -> List[str]:
        """Return names of all existing payload indexes."""
        request = proto.build_list_indexes_request()
        response = self._conn.call(self._conn.stub.ListIndexes, request)
        return list(response.fields)

    def drop_index(self, *, field_name: str) -> None:
        """Drop the payload index for `field_name`."""
        if not isinstance(field_name, str):
            raise TypeError("field_name must be a str")
        request = proto.build_drop_index_request(field_name=field_name)
        self._conn.call(self._conn.stub.DropIndex, request)


    @staticmethod
    def _validate_dense_vector(vector: DenseVector) -> None:
        if not isinstance(vector, DenseVector):
            raise TypeError(
                "vector must be a DenseVector. Use: DenseVector([1.0, 2.0, 3.0])"
            )

    def close(self) -> None:
        """
        Close the gRPC connection.
        """
        self._conn.close()

    # Context Manager
    # Will allow the usage of VortexDB with the 'with' keyword (Example given in examples/context_manager_usage.py)
    def __enter__(self) -> "VortexDB":
        return self

    def __exit__(self, exc_type, exc, tb) -> None:
        self.close()
