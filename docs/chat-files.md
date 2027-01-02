# Chat files

## Portable transcripts

Use **Import JSON** in the chat switcher for third-party transcripts. Save one UTF-8 JSON object per file,
up to 16 MiB. This is the `basalt-chat-v1` format.

```json
{
  "format": "basalt-chat-v1",
  "title": "Planning",
  "messages": [["user", "Where do we start?"], ["assistant", "Pick a date."]]
}
```

Supply at least one message. Each message is a pair of strings in chronological order.
The role is exactly `user` or `assistant` and the text must be nonempty. The title is optional.
Desktop removes control characters, keeps up to 120 title characters and adds the prefix `Imported · `.
Import creates a new chat in Ask mode without a project. IDs, timestamps, tools, files and queued actions
do not transfer. Review the message text before sharing an export.

## Agent storage

The Agent keeps internal records in `--chats-dir`. This format can change. For a text-only record named
`c_12345678-1234-4321-8123-123456789abc.json`, the corresponding JSON is

```json
{
  "id": "c_12345678-1234-4321-8123-123456789abc",
  "title": "Planning",
  "updated": 1735689600000,
  "turns": [{"role": "user", "content": "Where do we start?"}]
}
```

The required `id` is `c_` followed by a lowercase UUID and must match the filename without `.json`.
The required `title` is a string. Supply `updated` as an unsigned 64-bit integer counting milliseconds
since the Unix epoch. Quoting the number makes it a string and invalidates the record. Omitted `updated`
defaults to zero and omitted `turns` defaults to an empty list.

When listing or searching chats, the Agent reports unreadable or invalid records on standard error and
skips invalid records. If reading a file fails, its last known summary stays available. Correct the indicated file and refresh the list.
