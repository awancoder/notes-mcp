# awan-notes-mcp

An [MCP](https://modelcontextprotocol.io) server for [Awan Notes](https://notes.awandigitals.com). It lets an AI agent
(Hermes Agent, Claude Desktop, Cursor, and others) search, read, and write the Markdown notes and To-Do lists in an Awan Notes
folder, using the exact Awan Notes formats.

It talks to the agent over **stdio**: the agent starts the program itself, so there is no network port for the protocol
and nothing to authenticate. It only ever touches the folder you give it.

## Install

Download the program for your system from the [latest release](https://github.com/awancoder/notes-mcp/releases/latest).
No Rust and no source code are needed.

Linux and macOS (installs to `~/.local/bin/awan-notes-mcp`):

```sh
mkdir -p ~/.local/bin && curl -fsSL "https://github.com/awancoder/notes-mcp/releases/latest/download/awan-notes-mcp-$(uname -m | sed 's/arm64/aarch64/')-$(uname -s | sed 's/Linux/unknown-linux-musl/;s/Darwin/apple-darwin/').tar.gz" | tar -xz -C ~/.local/bin
```

Windows (PowerShell, installs to `%USERPROFILE%\awan-notes-mcp`):

```powershell
iwr https://github.com/awancoder/notes-mcp/releases/latest/download/awan-notes-mcp-x86_64-pc-windows-msvc.zip -OutFile awan-notes-mcp.zip; Expand-Archive awan-notes-mcp.zip -DestinationPath $HOME\awan-notes-mcp -Force
```

Each release also contains `SHA256SUMS`. To verify a download, compare the checksum of the archive with the line for it in that file.

Available builds: Linux x86_64 and aarch64 (static, any distribution), macOS Intel and Apple Silicon, Windows x86_64.
The binaries are not code-signed. On Windows, SmartScreen may warn the first time; that is expected for unsigned programs.

## Use

```sh
awan-notes-mcp --workspace /path/to/your/notes
```

| Option | Meaning |
| --- | --- |
| `--workspace`, `-w` | The Awan Notes folder (or `AWAN_NOTES_WORKSPACE`). Defaults to the current folder. |
| `--read-only` | Hide and refuse every tool that changes files (or `AWAN_NOTES_READ_ONLY=1`). |
| `--ws-port`, `-p` | Port of the optional live-UI bridge on `127.0.0.1` (default 9123, `0` turns it off; or `AWAN_NOTES_MCP_PORT`). |

`AWAN_NOTES_UTC_OFFSET_MINUTES` (for example `420`) sets the time zone used for default dates and times in the To-Do tools.
`AWAN_MCP_ALLOWED_ORIGINS` lists extra web origins allowed to connect to the live-UI bridge.

MCP client configuration (example for an agent that reads `mcp_servers` from a YAML file):

```yaml
mcp_servers:
  awan-notes:
    command: "/home/user/.local/bin/awan-notes-mcp"
    args: ["--workspace", "/home/user/notes"]
```

The same entry as JSON, for clients such as Claude Desktop or Cursor:

```json
{
  "mcpServers": {
    "awan-notes": {
      "command": "/home/user/.local/bin/awan-notes-mcp",
      "args": ["--workspace", "/home/user/notes"]
    }
  }
}
```

## Tools

Notes: `get_workspace_info`, `list_notes`, `read_note`, `create_note`, `update_note`, `patch_note`, `delete_note`,
`move_note`, `search_notes`, `list_tags`, `get_graph`.

To-Do: `todo_list_lists`, `todo_get_tasks`, `todo_add_task`, `todo_set_done`, `todo_create_list`.

Live UI (only when Awan Notes is open in a browser on the same computer): `ui_get_state`, `ui_open_note`, `ui_go_home`,
`ui_control_graph`, `ui_refresh_workspace`.

## Safety

- Only the given folder is reachable. Path traversal and symlinks are refused, and `.git`, `.awannotes` and `.awantodo`
  are blocked from the note tools.
- Encrypted text (`awan-encrypted`) is never shown; it appears as `[encrypted]` and cannot be overwritten by the write tools.
- To-Do tools never delete tasks.
- The live-UI bridge listens on `127.0.0.1` only and checks the browser Origin. It carries UI commands, not note contents.
  Use `--ws-port 0` when no browser is involved (for example on a server).

## Build from source

```sh
cargo build --release
```

The binary is `target/release/awan-notes-mcp`. Run the tests with `cargo test`.

## Releases

Pushing a tag such as `v0.1.0` runs `.github/workflows/release.yml`, which builds all platforms and publishes the release with
`SHA256SUMS`. A committed `Cargo.lock` is required.
