"""Regression: search must keep working after a document is deleted."""
from core.config import settings
from db.vector_store import NumpyVectorStore


def _store(tmp_path, monkeypatch) -> NumpyVectorStore:
    monkeypatch.setattr(settings, "chroma_persist_dir", str(tmp_path))
    store = NumpyVectorStore()
    store.upsert_chunks(["alpha beta", "gamma delta"], [[1.0, 0.0], [0.0, 1.0]], [{}, {}], "a")
    store.upsert_chunks(["epsilon zeta", "eta theta"], [[1.0, 1.0], [0.5, 1.0]], [{}, {}], "b")
    return store


def test_search_after_delete_returns_only_remaining_documents(tmp_path, monkeypatch):
    store = _store(tmp_path, monkeypatch)
    assert store.delete_document("a") == 2

    results = store.similarity_search("epsilon", [1.0, 0.0])

    assert {r["metadata"]["doc_id"] for r in results} == {"b"}
    assert results[0]["text"] == "epsilon zeta"


def test_search_after_deleting_everything_is_empty(tmp_path, monkeypatch):
    store = _store(tmp_path, monkeypatch)
    store.delete_document("a")
    store.delete_document("b")
    assert store.similarity_search("epsilon", [1.0, 0.0]) == []
