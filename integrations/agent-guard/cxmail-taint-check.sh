#!/bin/sh
# Parse only the outer event's session_id. A regex on JSON can read an ID
# inside tool_input instead. Fail closed if the policy process fails.
exec /usr/bin/python3 -I "$(dirname "$0")/cxmail-taint.py" --check
