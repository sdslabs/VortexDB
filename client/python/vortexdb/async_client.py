from typing import List, Tuple

from vortexdb import protoutils as proto
from vortexdb.async_connection import AsyncGRPCConnection
from vortexdb.config import VortexDBConfig
from vortexdb.models import DenseVector, FieldType, Filter, FilterMode, Payload, Point, Similarity, SearchQuery


class AsyncVortexDB:
    """High-level async Python client for VortexDB."""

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

        self._conn = AsyncGRPCConnection(self._config)

    async def insert(self, *, vector: DenseVector, payload: Payload) -> str:
        """
        Insert a vector with payload.
        Returns: point_id (str)
        """
        if not isinstance(vector, DenseVector):
            raise TypeError(
                "vector must be a DenseVector. Use: DenseVector([1.0, 2.0, 3.0])"
            )

        request = proto.build_insert_request(
            vector=vector,
            payload=payload,
        )

        response = await self._conn.call(
            self._conn.stub.InsertVector,
            request,
        )

        return response.id.value

    async def batch_insert(
        self, *, items: list[tuple[DenseVector, Payload]]
    ) -> list[str]:
        """
        Insert multiple vectors.
        Returns: list of point_id (str)
        """
        request = proto.build_batch_insert_request(items=items)

        response = await self._conn.call(
            self._conn.stub.InsertVectorsBatch,
            request,
        )

        return [pid.id.value for pid in response.ids]

    async def get(self, *, point_id: str) -> Point | None:
        """
        Retrieve a point by ID.
        """
        request = proto.build_point_id_request(point_id)

        response = await self._conn.call(
            self._conn.stub.GetPoint,
            request,
        )

        if response is None:
            return None

        return Point.from_proto(response)

    async def delete(self, *, point_id: str) -> None:
        """
        Delete a point by ID.
        """
        request = proto.build_point_id_request(point_id)

        await self._conn.call(
            self._conn.stub.DeletePoint,
            request,
        )

    async def search(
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
            if not isinstance(vector, DenseVector):
                raise TypeError(
                    "vector must be a DenseVector. Use: DenseVector([1.0, 2.0, 3.0])"
                )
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

        response = await self._conn.call(
            self._conn.stub.SearchPoints,
            request,
        )

        return [
            (pid.id.value, score)
            for pid, score in zip(response.result_point_ids, response.scores)
        ]

    async def batch_search(
        self,
        *,
        queries,
        similarity: Similarity | None = None,
        limit: int | None = None,
        ef: int | None = None,
        filter: Filter | None = None,
        filter_mode: FilterMode | None = None,
    ) -> List[List[Tuple[str, float]]]:
        """
        Flexible batch search.

        Accepts:
        - List[SearchQuery]
        - List[(DenseVector, Similarity, int[, Filter[, FilterMode]])]
        - List[(DenseVector, Similarity)] + global limit
        - List[(DenseVector, int)] + global similarity
        - List[DenseVector] + global similarity + limit
        """
        normalized = proto.normalize_batch_queries(queries=queries, similarity=similarity, limit=limit, filter=filter, filter_mode=filter_mode)

        request = proto.build_batch_search_request(queries=normalized, ef=ef)
        response = await self._conn.call(self._conn.stub.SearchPointsBatch, request)
        return [
            [
                (pid.id.value, score)
                for pid, score in zip(result.result_point_ids, result.scores)
            ]
            for result in response.results
        ]

    async def create_index(self, *, field_name: str, field_type: FieldType) -> None:
        """Create a payload index for `field_name` with the given FieldType."""
        if not isinstance(field_name, str):
            raise TypeError("field_name must be a str")
        if not isinstance(field_type, FieldType):
            raise TypeError("field_type must be a FieldType enum")

        request = proto.build_create_index_request(
            field_name=field_name,
            field_type=field_type,
        )

        await self._conn.call(
            self._conn.stub.CreateIndex,
            request,
        )

    async def list_indexes(self) -> List[str]:
        """Return names of all existing payload indexes."""
        request = proto.build_list_indexes_request()

        response = await self._conn.call(
            self._conn.stub.ListIndexes,
            request,
        )

        return list(response.fields)

    async def drop_index(self, *, field_name: str) -> None:
        """Drop the payload index for `field_name`."""
        if not isinstance(field_name, str):
            raise TypeError("field_name must be a str")

        request = proto.build_drop_index_request(field_name=field_name)

        await self._conn.call(
            self._conn.stub.DropIndex,
            request,
        )

    async def close(self) -> None:
        """
        Close the async gRPC connection.
        """
        await self._conn.close()

    async def __aenter__(self) -> "AsyncVortexDB":
        return self

    async def __aexit__(self, exc_type, exc, tb) -> None:
        await self.close()
