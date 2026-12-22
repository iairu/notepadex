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

- `< ./file.json` as a line of the body sends that file; `<@ ./file.json` fills in its variables first.
- `Authorization: Basic user:password` is encoded for you.
- Form fields (`application/x-www-form-urlencoded`) may stand on a line each, beginning with `&`.
- `GRAPHQL address`, or the header `X-Request-Type: GraphQL`: the body is a query, then an empty
  line and the variables as JSON.
- A `curl …` command in place of a request is sent as it is.

Scripts of the JetBrains client (`< {% … %}`, `> {% … %}`) and `>> file` are left out, and the
panel says so.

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

- HTTP/1.1 only. Certificates have to be valid (`curl --insecure` has no counterpart).
- 50 MB of a body are kept.
- A redirect to another server does not take `Authorization`, cookies and other secret headers along.
- In the web app the browser sends the requests, so they only reach servers that allow it (CORS).
  Environments and body files are the ones open in tabs.
