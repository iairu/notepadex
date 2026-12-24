# HTTP client

Write HTTP requests in a `.http` (or `.rest`) file, send them from the editor, and read the
response beside them. The format is the one of the REST Client extension of VS Code and the
HTTP Client of the JetBrains IDEs, as far as both agree, so most of their files work as they are.

```http
@page = 2

### Log in
# @name login
POST {{host}}/login
Content-Type: application/json

{"user": "me", "password": "{{password}}"}

### The items, with the token of the response above
GET {{host}}/items
    ?page={{page}}
Authorization: Bearer {{login.response.body.$.token}}
```

Click ▶ in the margin, or press `Ctrl+Shift+Enter` with the caret in a request. **Run > HTTP
Client** has the rest: Send All Requests in File, Cancel, the response panel, cURL, environments
and cookies. *New HTTP Request* opens an example. Every command is in the command palette, and can
have a key of its own in the Shortcut Mapper.

## Requests

- `###` stands between requests; the text after it is a title.
- `METHOD address`, then headers, an empty line and the body. Without a method it is a `GET`.
  Lines that start with `?` or `&` continue the address.
- `#` and `//` start comments before the body. Some set something:

  | Comment | What it does |
  | --- | --- |
  | `# @name login` | names the request, for `{{login.response…}}` |
  | `# @no-redirect` | shows a redirect instead of following it |
  | `# @timeout 5` | seconds to wait (120 without it) |
  | `# @no-cookie-jar` | sends and keeps no cookies |
  | `# @proto ./api.proto` | describes a [gRPC](#grpc) service |
  | `# @import-path ./protos` | where the imports of that file are looked for |

- `< ./file.json` as a line of the body sends that file; `<@ ./file.json` fills in its variables first.
- `Authorization: Basic user:password` is encoded for you.
- Form fields (`application/x-www-form-urlencoded`) may stand on a line each, beginning with `&`.
- `GRAPHQL address`, or the header `X-Request-Type: GraphQL`: the body is a query, then an empty
  line and the variables as JSON.
- A `curl …` command in place of a request is sent as it is.

`>> file` and `<> file` of the JetBrains client are left out, and the panel says so.

### HTTP/2

An `https` server that has HTTP/2 is spoken to with it, others with HTTP/1.1. The version after the
address decides otherwise: `GET {{host}}/items HTTP/1.1`, or `HTTP/2` for nothing else, which also
works for `http://` addresses (without an upgrade, "prior knowledge"). The panel shows which one
was used.

## WebSocket

```http
### Chat
WEBSOCKET ws://localhost:3000/chat
Authorization: Bearer {{token}}

{"join": "room"}
=== wait-for-server
{"say": "Hello"}
```

`===` on a line stands between messages. `=== wait-for-server` waits for an answer before the next
one; write it twice for two answers. A request to a `ws://` or `wss://` address is a WebSocket
without the word, too.

The panel shows the messages of both sides as they come. The connection stays open: type more in
the box below them (`Ctrl+Enter` sends), and press *Disconnect* when you are done. *Send All
Requests in File* closes it after the last message of the file, so end with
`=== wait-for-server` when that one gets an answer.

`{{chat.response.body.$.id}}` reads the last message of the server, once the connection is closed.

## gRPC

```http
### One item
# @proto ./shop.proto
GRPC localhost:50051/shop.Items/Get
Authorization: Bearer {{token}}

{"id": 7}
```

The address ends with `package.Service/Method`, the headers are the metadata, and the message is
JSON. `grpcs://` or `https://` before the address encrypts the connection.

Without `# @proto` the server is asked to describe itself (server reflection). Several messages for
a method that takes a stream stand between `===`, with `=== wait-for-server` as above. The answers
of a method that returns a stream show as they come, and are a JSON list in the end.

## Scripts

JavaScript in `> {% … %}` after a request checks its answer, and in `< {% … %}` before the request
line it runs before the request is sent. `> ./check.js` and `< ./prepare.js` run a file.

```http
### Log in
< {%
  request.variables.set("user", "me" + Date.now());
%}
POST {{host}}/login
Content-Type: application/json

{"user": "{{user}}"}

> {%
  client.test("Logged in", () => {
    client.assert(response.status === 200, `The status is ${response.status}`);
    client.assert(response.body.token, "There is no token");
  });
  client.global.set("token", response.body.token);
%}
```

The *Tests* page has the tests, what `client.log` wrote and the variables that scripts set. How many
passed also stands after the line of the request. *Send All Requests in File* goes on after a failed
test, and stops at a request that gets no answer.

| Name | What it is |
| --- | --- |
| `client.test(name, function)` | a test; it fails when the function throws |
| `client.assert(condition, message)` | throws when the condition is false |
| `client.log(…)`, `console.log(…)` | writes to the *Tests* page |
| `client.global.set(name, value)` | a variable for all later requests, until NotepadEX is closed; also `get`, `clear`, `clearAll`, `isEmpty` |
| `client.exit()` | ends the scripts |
| `response.status`, `response.version`, `response.millis` | the answer |
| `response.body` | an object when it is JSON, a text otherwise |
| `response.headers.valueOf(name)`, `valuesOf(name)` | its headers; `response.trailers` too |
| `response.contentType.mimeType`, `.charset` | |
| `response.messages` | of a WebSocket: a list of `{sent, text, binary, millis}` |
| `response.grpc` | `{code, status, message}`, such as `5`, `"NOT_FOUND"` |
| `request.variables.set(name, value)`, `get(name)` | a variable for this request only |
| `request.environment.get(name)` | a variable of the environment |
| `request.method`, `request.url`, `request.headers`, `request.body` | the request: `url.getRaw()`, `url.tryGetSubstituted()`, `headers.findByName(name)` |

What scripts set wins over the variables of the file and the environment. Scripts reach no files and
no network, and are stopped after 10 seconds. `import` and the `crypto` object of the JetBrains
client are not there.

## Variables

`{{name}}` is looked up in the file (`@name = value`), then in the chosen environment. A variable
without a value is an error, not an empty text. To send a text that has `{{…}}` itself, put it in
a file and use `< file`.

| Variable | Value |
| --- | --- |
| `{{$uuid}}`, `{{$guid}}` | a random UUID |
| `{{$randomInt 1 100}}` | a number from 1 to 99 |
| `{{$timestamp}}`, `{{$timestamp -1 d}}` | Unix time, moved by `y M w d h m s ms` |
| `{{$isoTimestamp}}` | `2026-12-22T16:00:00.000Z` |
| `{{$datetime rfc1123}}`, `{{$datetime "YYYY-MM-DD" 1 w}}` | a date in UTC; `$localDatetime` in local time |
| `{{$processEnv NAME}}`, `{{$env.NAME}}` | an environment variable of the system |
| `{{$dotenv NAME}}` | from the nearest `.env` file |
| `{{login.response.body.$.items[0].id}}` | from the response to the request named `login` |
| `{{login.response.headers.Location}}` | one of its headers; `login.request…` works too |

## Environments

`http-client.env.json` holds an object for each environment. `$shared` is for all of them. It is
looked for in the document's folder, then in the folders above.

```json
{
  "$shared": { "version": "v1" },
  "dev": { "host": "http://localhost:3000" },
  "production": { "host": "https://api.example.com" }
}
```

Secrets go into `http-client.private.env.json`, of the same form. Its values win over the others.
Keep that file out of git. Pick the environment at the top of the response panel.

## The response

The panel shows the status, the time and the size, and the body with its colours, JSON and XML
indented (*Raw* shows it as it came), or the picture. *Headers* has the redirects too, and
*Request* what was sent, with the variables filled in. *Save…* writes the body byte for byte.

*History* has the last 200 requests. What is kept between runs (`http-client.json` in the settings
folder) is the time, the address, the file and how it went: no headers and no bodies, and
the values of private variables and `token=…` in an address are left out. The responses
themselves are kept only while NotepadEX runs.

## cURL

- **Copy Request as cURL** copies the request at the caret for bash (also Git Bash and WSL), with
  the values of its variables, secrets included.
- **Paste cURL as HTTP Request** turns the command in the clipboard into a request: what *Copy as
  cURL* of a browser gives, for bash or for the Windows command prompt. With a cURL command
  selected, or at the caret of a `.http` file, it converts that one.

## Limits

- No HTTP/3. Certificates have to be valid (`curl --insecure` has no counterpart).
- 50 MB of a body are kept.
- A redirect to another server does not take `Authorization`, cookies and other secret headers along.
- In the web app the browser sends the requests, so they only reach servers that allow it (CORS).
  Environments, scripts and body files are the ones open in tabs. A browser sends no gRPC, no headers
  with a WebSocket (only `Sec-WebSocket-Protocol`), and picks the version of HTTP itself.
