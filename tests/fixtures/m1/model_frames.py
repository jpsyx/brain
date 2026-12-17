"""Protocol-specific SSE and JSON frame builders for LoopbackModelServer."""
from __future__ import annotations

import hashlib
import json
import time
from dataclasses import dataclass
from typing import Any


def _stable_nonce_tag(nonce: str) -> str:
    return hashlib.sha256(nonce.encode("utf-8")).hexdigest()[:12]


@dataclass(frozen=True)
class ToolCallSpec:
    """Single deterministic tool-call frame emitted before final text."""

    name: str
    call_id: str
    arguments: dict[str, object]


@dataclass(frozen=True)
class TurnSpec:
    """Single expected turn matched by a fresh synthetic nonce."""

    nonce: str
    answer_text: str
    tool_call: ToolCallSpec | None = None


def protocol_for_path(path: str) -> str | None:
    if path in ("/v1/messages", "/messages"):
        return "anthropic"
    if path in ("/v1/responses", "/responses"):
        return "responses"
    if path in ("/v1/chat/completions", "/chat/completions"):
        return "chat"
    return None


def has_tool_result(payload: dict[str, Any], call_id: str) -> bool:
    for item in payload.get("messages", []) or []:
        if not isinstance(item, dict):
            continue
        if item.get("role") == "tool" and item.get("tool_call_id") == call_id:
            return True
        content = item.get("content")
        if isinstance(content, list):
            for block in content:
                if (
                    isinstance(block, dict)
                    and block.get("type") == "tool_result"
                    and block.get("tool_use_id") == call_id
                ):
                    return True
    for item in payload.get("input", []) or []:
        if (
            isinstance(item, dict)
            and item.get("type") == "function_call_output"
            and item.get("call_id") == call_id
        ):
            return True
    return False


def _sse(event: str | None, data: dict[str, Any] | str) -> str:
    payload = data if isinstance(data, str) else json.dumps(data)
    if event is None:
        return f"data: {payload}\n\n"
    return f"event: {event}\ndata: {payload}\n\n"


def build_sse_events(
    protocol: str,
    model_name: str,
    turn: TurnSpec,
    emit_tool: bool,
) -> list[str]:
    if protocol == "anthropic":
        return _anthropic_sse(model_name, turn, emit_tool)
    if protocol == "responses":
        return _responses_sse(model_name, turn, emit_tool)
    return _chat_sse(model_name, turn, emit_tool)


def _anthropic_sse(model_name: str, turn: TurnSpec, emit_tool: bool) -> list[str]:
    msg_id = f"msg_{_stable_nonce_tag(turn.nonce)}"
    events = [
        _sse(
            "message_start",
            {
                "type": "message_start",
                "message": {
                    "id": msg_id,
                    "type": "message",
                    "role": "assistant",
                    "model": model_name,
                    "content": [],
                    "stop_reason": None,
                    "usage": {"input_tokens": 10, "output_tokens": 1},
                },
            },
        )
    ]
    if emit_tool and turn.tool_call is not None:
        tc = turn.tool_call
        events.extend(
            [
                _sse(
                    "content_block_start",
                    {
                        "type": "content_block_start",
                        "index": 0,
                        "content_block": {
                            "type": "tool_use",
                            "id": tc.call_id,
                            "name": tc.name,
                            "input": {},
                        },
                    },
                ),
                _sse(
                    "content_block_delta",
                    {
                        "type": "content_block_delta",
                        "index": 0,
                        "delta": {
                            "type": "input_json_delta",
                            "partial_json": json.dumps(tc.arguments),
                        },
                    },
                ),
                _sse("content_block_stop", {"type": "content_block_stop", "index": 0}),
                _sse(
                    "message_delta",
                    {
                        "type": "message_delta",
                        "delta": {"stop_reason": "tool_use"},
                        "usage": {"output_tokens": 5},
                    },
                ),
            ]
        )
    else:
        events.extend(
            [
                _sse(
                    "content_block_start",
                    {
                        "type": "content_block_start",
                        "index": 0,
                        "content_block": {"type": "text", "text": ""},
                    },
                ),
                _sse(
                    "content_block_delta",
                    {
                        "type": "content_block_delta",
                        "index": 0,
                        "delta": {"type": "text_delta", "text": turn.answer_text},
                    },
                ),
                _sse("content_block_stop", {"type": "content_block_stop", "index": 0}),
                _sse(
                    "message_delta",
                    {
                        "type": "message_delta",
                        "delta": {"stop_reason": "end_turn"},
                        "usage": {"output_tokens": 5},
                    },
                ),
            ]
        )
    events.append(_sse("message_stop", {"type": "message_stop"}))
    return events


def _responses_sse(model_name: str, turn: TurnSpec, emit_tool: bool) -> list[str]:
    resp_id = f"resp_{_stable_nonce_tag(turn.nonce)}"
    created_at = int(time.time())
    usage = {"input_tokens": 10, "output_tokens": 5, "total_tokens": 15}
    if emit_tool and turn.tool_call is not None:
        tc = turn.tool_call
        args_json = json.dumps(tc.arguments)
        item = {
            "id": f"fc_{tc.call_id}",
            "type": "function_call",
            "status": "completed",
            "call_id": tc.call_id,
            "name": tc.name,
            "arguments": args_json,
        }
        return [
            _sse(
                "response.created",
                {
                    "type": "response.created",
                    "sequence_number": 0,
                    "response": {
                        "id": resp_id,
                        "object": "response",
                        "created_at": created_at,
                        "model": model_name,
                        "status": "in_progress",
                        "output": [],
                    },
                },
            ),
            _sse(
                "response.output_item.added",
                {
                    "type": "response.output_item.added",
                    "sequence_number": 1,
                    "output_index": 0,
                    "item": {**item, "status": "in_progress", "arguments": ""},
                },
            ),
            _sse(
                "response.function_call_arguments.delta",
                {
                    "type": "response.function_call_arguments.delta",
                    "sequence_number": 2,
                    "output_index": 0,
                    "item_id": item["id"],
                    "delta": args_json,
                },
            ),
            _sse(
                "response.function_call_arguments.done",
                {
                    "type": "response.function_call_arguments.done",
                    "sequence_number": 3,
                    "output_index": 0,
                    "item_id": item["id"],
                    "arguments": args_json,
                },
            ),
            _sse(
                "response.output_item.done",
                {
                    "type": "response.output_item.done",
                    "sequence_number": 4,
                    "output_index": 0,
                    "item": item,
                },
            ),
            _sse(
                "response.completed",
                {
                    "type": "response.completed",
                    "sequence_number": 5,
                    "response": {
                        "id": resp_id,
                        "object": "response",
                        "created_at": created_at,
                        "model": model_name,
                        "status": "completed",
                        "output": [item],
                        "usage": usage,
                    },
                },
            ),
        ]

    part = {"type": "output_text", "text": turn.answer_text, "annotations": []}
    msg_item = {
        "id": f"msg_{resp_id}",
        "type": "message",
        "role": "assistant",
        "status": "completed",
        "content": [part],
    }
    return [
        _sse(
            "response.created",
            {
                "type": "response.created",
                "sequence_number": 0,
                "response": {
                    "id": resp_id,
                    "object": "response",
                    "created_at": created_at,
                    "model": model_name,
                    "status": "in_progress",
                    "output": [],
                },
            },
        ),
        _sse(
            "response.output_item.added",
            {
                "type": "response.output_item.added",
                "sequence_number": 1,
                "output_index": 0,
                "item": {**msg_item, "status": "in_progress", "content": []},
            },
        ),
        _sse(
            "response.content_part.added",
            {
                "type": "response.content_part.added",
                "sequence_number": 2,
                "item_id": msg_item["id"],
                "output_index": 0,
                "content_index": 0,
                "part": {"type": "output_text", "text": "", "annotations": []},
            },
        ),
        _sse(
            "response.output_text.delta",
            {
                "type": "response.output_text.delta",
                "sequence_number": 3,
                "output_index": 0,
                "content_index": 0,
                "item_id": msg_item["id"],
                "delta": turn.answer_text,
            },
        ),
        _sse(
            "response.output_text.done",
            {
                "type": "response.output_text.done",
                "sequence_number": 4,
                "output_index": 0,
                "content_index": 0,
                "item_id": msg_item["id"],
                "text": turn.answer_text,
            },
        ),
        _sse(
            "response.content_part.done",
            {
                "type": "response.content_part.done",
                "sequence_number": 5,
                "item_id": msg_item["id"],
                "output_index": 0,
                "content_index": 0,
                "part": part,
            },
        ),
        _sse(
            "response.output_item.done",
            {
                "type": "response.output_item.done",
                "sequence_number": 6,
                "output_index": 0,
                "item": msg_item,
            },
        ),
        _sse(
            "response.completed",
            {
                "type": "response.completed",
                "sequence_number": 7,
                "response": {
                    "id": resp_id,
                    "object": "response",
                    "created_at": created_at,
                    "model": model_name,
                    "status": "completed",
                    "output": [msg_item],
                    "usage": usage,
                },
            },
        ),
    ]


def _chat_sse(model_name: str, turn: TurnSpec, emit_tool: bool) -> list[str]:
    comp_id = f"chatcmpl_{_stable_nonce_tag(turn.nonce)}"
    created = int(time.time())
    if emit_tool and turn.tool_call is not None:
        tc = turn.tool_call
        delta: dict[str, Any] = {
            "role": "assistant",
            "tool_calls": [
                {
                    "index": 0,
                    "id": tc.call_id,
                    "type": "function",
                    "function": {"name": tc.name, "arguments": json.dumps(tc.arguments)},
                }
            ],
        }
        finish_reason = "tool_calls"
    else:
        delta = {"role": "assistant", "content": turn.answer_text}
        finish_reason = "stop"
    return [
        _sse(
            None,
            {
                "id": comp_id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model_name,
                "choices": [{"index": 0, "delta": delta, "finish_reason": None}],
            },
        ),
        _sse(
            None,
            {
                "id": comp_id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model_name,
                "choices": [{"index": 0, "delta": {}, "finish_reason": finish_reason}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15},
            },
        ),
        _sse(None, "[DONE]"),
    ]


def build_json_response(
    protocol: str,
    model_name: str,
    turn: TurnSpec,
    emit_tool: bool,
) -> dict[str, Any]:
    if protocol == "anthropic":
        if emit_tool and turn.tool_call is not None:
            tc = turn.tool_call
            content: list[dict[str, Any]] = [
                {"type": "tool_use", "id": tc.call_id, "name": tc.name, "input": tc.arguments}
            ]
            stop_reason = "tool_use"
        else:
            content = [{"type": "text", "text": turn.answer_text}]
            stop_reason = "end_turn"
        return {
            "id": f"msg_{_stable_nonce_tag(turn.nonce)}",
            "type": "message",
            "role": "assistant",
            "model": model_name,
            "content": content,
            "stop_reason": stop_reason,
            "usage": {"input_tokens": 10, "output_tokens": 5},
        }
    if protocol == "responses":
        if emit_tool and turn.tool_call is not None:
            tc = turn.tool_call
            output: list[dict[str, Any]] = [
                {
                    "id": f"fc_{tc.call_id}",
                    "type": "function_call",
                    "status": "completed",
                    "call_id": tc.call_id,
                    "name": tc.name,
                    "arguments": json.dumps(tc.arguments),
                }
            ]
        else:
            output = [
                {
                    "id": f"msg_{_stable_nonce_tag(turn.nonce)}",
                    "type": "message",
                    "role": "assistant",
                    "status": "completed",
                    "content": [{"type": "output_text", "text": turn.answer_text}],
                }
            ]
        return {
            "id": f"resp_{_stable_nonce_tag(turn.nonce)}",
            "model": model_name,
            "status": "completed",
            "output": output,
        }
    if emit_tool and turn.tool_call is not None:
        tc = turn.tool_call
        message: dict[str, Any] = {
            "role": "assistant",
            "content": None,
            "tool_calls": [
                {
                    "id": tc.call_id,
                    "type": "function",
                    "function": {"name": tc.name, "arguments": json.dumps(tc.arguments)},
                }
            ],
        }
        finish_reason = "tool_calls"
    else:
        message = {"role": "assistant", "content": turn.answer_text}
        finish_reason = "stop"
    return {
        "id": f"chatcmpl_{_stable_nonce_tag(turn.nonce)}",
        "object": "chat.completion",
        "created": int(time.time()),
        "model": model_name,
        "choices": [{"index": 0, "message": message, "finish_reason": finish_reason}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15},
    }
