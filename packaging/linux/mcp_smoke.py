"""Start `super-md agent mcp` over stdio with the official MCP client and
read a note, as an agent would. Usage: mcp_smoke.py SUPER_MD NOTES_DIR"""
import asyncio
import sys

from mcp import Client
from mcp.client.stdio import StdioServerParameters, stdio_client


async def main(command: str, notes: str) -> None:
    params = StdioServerParameters(command=command, args=["agent", "mcp", "--root", notes], cwd=notes)
    async with Client(stdio_client(params)) as client:
        tools = await client.list_tools()
        assert len(tools.tools) >= 5, tools
        result = await client.call_tool("document_inspect", {"path": "a.md"})
        assert not result.is_error, result
        print(f"MCP OK: {len(tools.tools)} tools; a.md is {result.structured_content.get('format')}")


asyncio.run(main(*sys.argv[1:3]))
