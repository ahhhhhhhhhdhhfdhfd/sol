export type HttpMethod = "GET" | "POST" | "PUT" | "DELETE" | "HEAD" | "OPTIONS" | "PATCH"

type HttpQueryOrHeaderMap = { [string]: string | { string } }
--[=[
	@within Net

	A map of query parameters or headers.

	Each value may be a single string or an array of strings. Arrays add one
	entry per string, preserving order - useful for repeated query parameters
	and multi-value headers.
]=]
export type HttpQueryMap = HttpQueryOrHeaderMap
export type HttpHeaderMap = HttpQueryOrHeaderMap

--[=[
	@interface FetchParamsOptions
	@within Net

	Extra options for `FetchParams`.

	This is a dictionary that may contain one or more of the following values:

	* `decompress` - If the request body should be automatically decompressed when possible. Defaults to `true`
	* `redirects` - Controls redirect following. `false` disables following redirects entirely and returns the redirect response as-is, a number sets the maximum amount of redirects to follow, and `true` keeps the default limit of `10`.
	* `timeout` - A timeout for the entire request in seconds, covering connecting, sending and reading the response body. Must be finite and non-negative. A timeout of `0` only succeeds if the request can complete immediately.
]=]
export type FetchParamsOptions = {
	decompress: boolean?,
	redirects: (boolean | number)?,
	timeout: number?,
}

--[=[
	@interface FetchParams
	@within Net

	Parameters for sending network requests with `net.request`.

	This is a dictionary that may contain one or more of the following values:

	* `url` - The URL to send a request to. This is always required
	* `method` - The HTTP method verb, such as `"GET"`, `"POST"`, `"PATCH"`, `"PUT"`, or `"DELETE"`. Defaults to `"GET"`
	* `body` - The request body
	* `query` - A table of key-value pairs representing query parameters in the request path
	* `headers` - A table of key-value pairs representing headers
	* `options` - Extra options for things such as automatic decompression of response bodies
]=]
export type FetchParams = {
	url: string,
	method: HttpMethod?,
	body: (string | buffer)?,
	query: HttpQueryMap?,
	headers: HttpHeaderMap?,
	options: FetchParamsOptions?,
}

--[=[
	@interface FetchResponse
	@within Net

	Response type for sending network requests with `net.request`.

	This is a dictionary containing the following values:

	* `ok` - If the status code is a canonical success status code, meaning within the range 200 -> 299
	* `statusCode` - The status code returned for the request
	* `statusMessage` - The canonical status message for the returned status code, such as `"Not Found"` for status code 404
	* `headers` - A table of key-value pairs representing headers
	* `body` - The request body, or an empty string if one was not given
]=]
export type FetchResponse = {
	ok: boolean,
	statusCode: number,
	statusMessage: string,
	headers: HttpHeaderMap,
	body: string,
}

--[=[
	@interface DnsEntry
	@within Net

	One address returned by `net.resolve`.

	This is a dictionary containing the following values:

	* `address` - The IP address, such as `"127.0.0.1"` or `"::1"`
	* `family` - The address family, either `"IPv4"` or `"IPv6"`
	* `port` - The port the address was resolved for, `0` when none was given
]=]
export type DnsEntry = {
	address: string,
	family: "IPv4" | "IPv6",
	port: number,
}

--[=[
	@interface SocketAddress
	@within Net

	A resolved socket address, as returned by `TcpStream:getsockname` and
	`TcpStream:getpeername`.

	* `address` - The IP address
	* `family` - The address family, either `"IPv4"` or `"IPv6"`
	* `port` - The port
]=]
export type SocketAddress = {
	address: string,
	family: "IPv4" | "IPv6",
	port: number,
}

--[=[
	@interface ServeRequest
	@within Net

	Data type for requests in `net.serve`.

	This is a dictionary containing the following values:

	* `path` - The path being requested, relative to the root. Will be `/` if not specified
	* `query` - A table of key-value pairs representing query parameters in the request path
	* `method` - The HTTP method verb, such as `"GET"`, `"POST"`, `"PATCH"`, `"PUT"`, or `"DELETE"`. Will always be uppercase
	* `headers` - A table of key-value pairs representing headers
	* `body` - The request body, or an empty string if one was not given
]=]
export type ServeRequest = {
	path: string,
	query: { [string]: string? },
	method: HttpMethod,
	headers: { [string]: string },
	body: string,
}

--[=[
	@interface ServeResponse
	@within Net

	Response type for requests in `net.serve`.

	This is a dictionary that may contain one or more of the following values:

	* `status` - The status code for the request, in the range `100` -> `599`. Will be `200` if not specified
	* `headers` - A table of key-value pairs representing headers
	* `body` - The response body
]=]
export type ServeResponse = {
	status: number?,
	headers: { [string]: string }?,
	body: (string | buffer)?,
}

type ServeHttpHandler = (request: ServeRequest) -> string | ServeResponse
type ServeWebSocketHandler = (socket: WebSocket) -> ()

--[=[
	@interface ServeConfig
	@within Net

	Configuration for `net.serve`.

	This may contain one of or more of the following values:

	* `address` for setting the IP address to serve from. Defaults to the loopback interface (`http://localhost`).
	* `handleRequest` for handling normal http requests, equivalent to just passing a function to `net.serve`
	* `handleWebSocket` for handling web socket requests, which will receive a `WebSocket` object as its first and only parameter

	When setting `address`, the `handleRequest` callback must also be defined.

	### Example Usage

	```luau
	net.serve(8080, {
		address = "http://0.0.0.0",
		handleRequest = function(request)
			return {
				status = 200,
				body = "Echo:\n" .. request.body,
			}
		end
	})
	```
]=]
export type ServeConfig = {
	address: string?,
	handleRequest: ServeHttpHandler?,
	handleWebSocket: ServeWebSocketHandler?,
}

--[=[
	@interface ServeHandle
	@within Net

	A handle to a currently running web server.

	This contains the following values:

	* `ip` - The IP address that the web server is listening on
	* `port` - The port that the web server is listening on
	* `address` - The address the web server is listening on as `"ip:port"`
	* `stop` - A method to gracefully shut down the web server
]=]
export type ServeHandle = {
	ip: string,
	port: number,
	address: string,
	stop: (self: ServeHandle) -> (),
}

--[=[
	@interface WebSocket
	@within Net

	A reference to a web socket connection.

	The web socket may be in either an "open" or a "closed" state, changing its current behavior.

	When open:

	* Any function on the socket such as `send`, `next` or `close` can be called without erroring
	* `next` can be called to yield until the next message is received or the socket becomes closed

	When closed:

	* `next` will no longer return any message(s) and instead instantly return nil
	* `send` will throw an error stating that the socket has been closed

	Once the websocket has been closed, `closeCode` will no longer be nil, and will be populated with a close
	code according to the [WebSocket specification](https://www.iana.org/assignments/websocket/websocket.xhtml).
	This will be an integer between 1000 and 4999, where 1000 is the canonical code for normal, error-free closure.

	`closeReason` is populated with the reason sent by the peer (or by us when closing) alongside the close code,
	and stays nil when no reason was given.

	Ping and pong control frames are handled automatically - `next` only ever returns data messages, and `ping`
	sends a ping frame whose pong reply is processed internally.
]=]
export type WebSocket = {
	closeCode: number?,
	closeReason: string?,
	close: (self: WebSocket, code: number?, reason: string?) -> (),
	ping: (self: WebSocket, payload: (string | buffer)?) -> (),
	send: (self: WebSocket, message: (string | buffer)?, asBinaryMessage: boolean?) -> (),
	next: (self: WebSocket) -> string?,
	isClosed: (self: WebSocket) -> boolean,
	is_closed: (self: WebSocket) -> boolean,
}

--[=[
	@interface TcpConfig
	@within Net

	Configuration options for a TCP stream.

	### Example Usage

	```luau
	-- Plain TCP connection
	local stream = net.tcp.connect("example.com", 80)

	-- TLS connection (shorthand)
	local stream = net.tcp.connect("example.com", 443, true)

	-- TLS connection (explicit config)
	local stream = net.tcp.connect("example.com", 443, { tls = true })

	-- Connection with custom TTL
	local stream = net.tcp.connect("192.168.1.100", 8080, {
		tls = false,
		ttl = 128
	})
	```
]=]
export type TcpConfig = {
	--[=[
		Whether or not to use TLS encryption.

		Defaults to `false`.
	]=]
	tls: boolean?,
	--[=[
		The TTL to use for packets sent over the socket.
	]=]
	ttl: number?,
}

--[=[
	@interface TcpStream
	@within Net

	A plain TCP stream, which may also be backed by a TLS connection.

	### Example Usage

	```luau
	local net = require("@sol/net")

	local conn = net.tcp.connect("example.com", 80)

	conn:write("GET / HTTP/1.1\r\nHost: example.com\r\n\r\n")

	local response = conn:read()
	print(response)

	conn:close()
	```
]=]
export type TcpStream = {
	--[=[
		The local IP address of the socket, if any.
	]=]
	localIp: string?,
	--[=[
		The local port of the socket, if any.
	]=]
	localPort: number?,
	--[=[
		The remote IP address of the socket, if any.
	]=]
	remoteIp: string?,
	--[=[
		The remote port of the socket, if any.
	]=]
	remotePort: number?,
	--[=[
		The local address of the socket as `"ip:port"`, if any.
	]=]
	localAddress: string?,
	--[=[
		The remote address of the socket as `"ip:port"`, if any.
	]=]
	remoteAddress: string?,
	--[=[
		Returns the local address of the socket as a table with `address`,
		`port` and `family` fields, or `nil` if it is unavailable.
	]=]
	getsockname: (self: TcpStream) -> SocketAddress?,
	--[=[
		Returns the remote address of the socket as a table with `address`,
		`port` and `family` fields, or `nil` if it is unavailable.
	]=]
	getpeername: (self: TcpStream) -> SocketAddress?,
	--[=[
		Sets both the read and write timeout, in seconds.

		Passing `nil` clears the timeouts. A timeout of `0` only succeeds when
		the operation can complete immediately.
	]=]
	settimeout: (self: TcpStream, seconds: number?) -> (),
	--[=[
		Returns a table with the current `read` and `write` timeouts, in seconds.
		Fields are `nil` when no timeout is set.
	]=]
	gettimeout: (self: TcpStream) -> { read: number?, write: number? },
	--[=[
		Sets the read timeout, in seconds. `nil` clears it.
	]=]
	setreadtimeout: (self: TcpStream, seconds: number?) -> (),
	--[=[
		Returns the read timeout in seconds, or `nil` if none is set.
	]=]
	getreadtimeout: (self: TcpStream) -> number?,
	--[=[
		Sets the write timeout, in seconds. `nil` clears it.
	]=]
	setwritetimeout: (self: TcpStream, seconds: number?) -> (),
	--[=[
		Returns the write timeout in seconds, or `nil` if none is set.
	]=]
	getwritetimeout: (self: TcpStream) -> number?,
	--[=[
		Whether the stream has been closed, either explicitly with `close`
		or after the peer closed it (end of stream).
	]=]
	isClosed: (self: TcpStream) -> boolean,
	--[=[
		Alias for `isClosed`.
	]=]
	is_closed: (self: TcpStream) -> boolean,
	--[=[
		Closes the underlying I/O for the stream.

		Any writes will throw an error after this method is called.
	]=]
	close: (self: TcpStream) -> (),
	--[=[
		Writes the given data to the stream.

		- If the stream is closed, this will throw an error.
	]=]
	write: (self: TcpStream, data: string | buffer) -> (),
	--[=[
		Reads data from the stream, returning a string up to the given `size`.

		- If there is no data to read, this will yield until data is available.
		- If the stream is closed, this will return `nil`.
	]=]
	read: (self: TcpStream, size: number?) -> string?,
	--[=[
		Reads until the peer closes the stream, the stream is closed, or a
		read timeout fires, returning everything that was read.

		Throws an error if a read timeout fires before the stream is closed.
	]=]
	readAll: (self: TcpStream) -> string,
	--[=[
		Alias for `readAll`.
	]=]
	read_all: (self: TcpStream) -> string,
}

--[=[
	@interface TcpListener
	@within Net

	A listening TCP socket, created by `net.tcp.listen`.

	### Example Usage

	```luau
	local net = require("@sol/net")

	local listener = net.tcp.listen(0)
	print("listening on", listener.localAddress)

	local client = net.tcp.connect("127.0.0.1", listener.localPort)
	local server = assert(listener:accept(5))

	server:write("hello")
	print(client:read())
	```
]=]
export type TcpListener = {
	--[=[
		The local IP address the listener is bound to, if any.
	]=]
	localIp: string?,
	--[=[
		The local port the listener is bound to, if any.
	]=]
	localPort: number?,
	--[=[
		The local address of the listener as `"ip:port"`, if any.
	]=]
	localAddress: string?,
	--[=[
		Accepts one incoming connection.

		* With no timeout (or `nil`), waits until a connection arrives.
		* With a timeout of `0`, polls once and returns `nil` if nothing is
		  pending.
		* With a positive timeout, waits at most that many seconds.

		Returns `nil` when the listener is closed or the timeout elapses.

		Only one `accept` may be pending at a time; a second concurrent call
		throws an error.
	]=]
	accept: (self: TcpListener, timeout: number?) -> TcpStream?,
	--[=[
		Closes the listener. Pending and future `accept` calls return `nil`.
	]=]
	close: (self: TcpListener) -> (),
	--[=[
		Whether the listener has been closed.
	]=]
	isClosed: (self: TcpListener) -> boolean,
	--[=[
		Alias for `isClosed`.
	]=]
	is_closed: (self: TcpListener) -> boolean,
}

--[=[
	TCP primitives for the `net` library

	Provides low-level TCP socket functionality for creating custom network
	protocols or communicating with services that don't use HTTP - for all
	HTTP usage, please use the `request` and `serve` HTTP functions instead.
]=]
local tcp = {}

--[=[
	Connects to the given host and port, returning a `TcpStream`.

	For additional details, see the documentation for the `TcpConfig` and `TcpStream` types.

	Will throw an error if the connection fails.

	@param host The host to connect to, either a DNS name or IP address
	@param port The port to connect to
	@param config The optional configuration to use for the stream
	@return A connected TcpStream ready for reading and writing
]=]
function tcp.connect(host: string, port: number, config: (true | TcpConfig)?): TcpStream
	return nil :: any
end

--[=[
	Creates a TCP listener bound to the given port.

	Passing port `0` asks the operating system for a free port; read it back
	from `localPort` on the returned listener.

	Will throw an error if binding fails.

	@param port The port to listen on, `0` for any free port
	@param address The IP address to bind to, defaults to `"127.0.0.1"`
	@return A listening TcpListener
]=]
function tcp.listen(port: number, address: string?): TcpListener
	return nil :: any
end

--[=[
	@interface UdpSocket
	@within Net

	A bound UDP socket, created by `net.udp.bind`.

	UDP is connectionless: `sendTo` / `receiveFrom` work with an explicit
	peer address, while `connect` fixes a default peer for `send` / `receive`.

	Reads return `nil` when the socket is closed or the read timeout elapses;
	operations that fail (for example sending on a closed socket) throw.

	### Example Usage

	```luau
	local net = require("@sol/net")

	local server = net.udp.bind(0)
	local client = net.udp.bind(0)

	client:sendTo("hello", "127.0.0.1", server.localPort)
	local message, from = server:receiveFrom()
	print(message, from.address, from.port)
	```
]=]
export type UdpSocket = {
	--[=[
		The local IP address the socket is bound to, if any.
	]=]
	localIp: string?,
	--[=[
		The local port the socket is bound to, if any.
	]=]
	localPort: number?,
	--[=[
		The local address of the socket as `"ip:port"`, if any.
	]=]
	localAddress: string?,
	--[=[
		The connected peer IP address, if `connect` has been called.
	]=]
	remoteIp: string?,
	--[=[
		The connected peer port, if `connect` has been called.
	]=]
	remotePort: number?,
	--[=[
		The connected peer address as `"ip:port"`, if any.
	]=]
	remoteAddress: string?,
	--[=[
		Returns the local address as a table with `address`, `port` and
		`family` fields, or `nil` if it is unavailable.
	]=]
	getsockname: (self: UdpSocket) -> SocketAddress?,
	--[=[
		Returns the connected peer address as a table with `address`, `port`
		and `family` fields, or `nil` when not connected.
	]=]
	getpeername: (self: UdpSocket) -> SocketAddress?,
	--[=[
		Sets both the read and write timeout, in seconds.

		Passing `nil` clears the timeouts. A timeout of `0` only succeeds
		when the operation can complete immediately.
	]=]
	settimeout: (self: UdpSocket, seconds: number?) -> (),
	--[=[
		Returns a table with the current `read` and `write` timeouts, in
		seconds. Fields are `nil` when no timeout is set.
	]=]
	gettimeout: (self: UdpSocket) -> { read: number?, write: number? },
	--[=[
		Connects the socket, fixing the default peer used by `send` and
		`receive`. Does not send anything.
	]=]
	connect: (self: UdpSocket, host: string, port: number) -> (),
	--[=[
		Sends one datagram to the connected peer, returning the number of
		bytes sent. Throws when the socket is not connected.
	]=]
	send: (self: UdpSocket, data: string | buffer) -> number,
	--[=[
		Sends one datagram to the given host and port, returning the number
		of bytes sent.
	]=]
	sendTo: (self: UdpSocket, data: string | buffer, host: string, port: number) -> number,
	--[=[
		Receives one datagram from the connected peer, or from any source
		when not connected. Returns `nil` on timeout or close.
	]=]
	receive: (self: UdpSocket, size: number?) -> string?,
	--[=[
		Receives one datagram and the address it came from. `size` defaults
		to `1024` and is capped at `65535`; longer datagrams are truncated.
		Returns `nil` on timeout or close.
	]=]
	receiveFrom: (self: UdpSocket, size: number?) -> (string?, SocketAddress?),
	--[=[
		Closes the socket. Pending and future operations return `nil` or
		throw.
	]=]
	close: (self: UdpSocket) -> (),
	--[=[
		Whether the socket has been closed.
	]=]
	isClosed: (self: UdpSocket) -> boolean,
	--[=[
		Alias for `isClosed`.
	]=]
	is_closed: (self: UdpSocket) -> boolean,
}

--[=[
	UDP primitives for the `net` library

	Provides low-level UDP socket functionality for connectionless protocols,
	such as custom game protocols, discovery and broadcasting.
]=]
local udp = {}

--[=[
	Binds a UDP socket to the given port.

	Passing port `0` asks the operating system for a free port; read it back
	from `localPort` on the returned socket.

	Will throw an error if binding fails.

	@param port The port to bind to, `0` for any free port
	@param address The IP address to bind to, defaults to `"127.0.0.1"`
	@return A bound UdpSocket
]=]
function udp.bind(port: number, address: string?): UdpSocket
	return nil :: any
end

--[=[
	HTTP primitives for the `net` library

	Provides the `request` and `serve` functions for sending HTTP requests and
	creating HTTP servers.
]=]
local http = {}

--[=[
	Sends an HTTP request using the given url and / or parameters, and returns a dictionary that describes the response received.

	Only throws an error if a miscellaneous network or I/O error occurs, never for unsuccessful status codes.

	@param config The URL or request config to use
	@return A dictionary representing the response for the request
]=]
function http.request(config: string | FetchParams): FetchResponse
	return nil :: any
end

--[=[
	Creates an HTTP server that listens on the given `port`.

	This will ***not*** block and will keep listening for requests on the given `port`
	until the `stop` method on the returned `ServeHandle` has been called.

	@param port The port to use for the server
	@param handlerOrConfig The handler function or config to use for the server
]=]
function http.serve(port: number, handlerOrConfig: ServeHttpHandler | ServeConfig): ServeHandle
	return nil :: any
end

--[=[
	Web socket primitives for the `net` library

	Provides the `connect` function for connecting to web socket servers.
]=]
local ws = {}

--[=[
	Connects to a web socket at the given URL.

	Throws an error if the server at the given URL does not support
	web sockets, or if a miscellaneous network or I/O error occurs.

	@param url The URL to connect to
	@return A web socket handle
]=]
function ws.connect(url: string): WebSocket
	return nil :: any
end

--[=[
	DNS primitives for the `net` library

	Provides host name resolution using the operating system resolver.
]=]
local dns = {}

--[=[
	Resolves a host name to a list of addresses.

	@param host The host to resolve, optionally as `"host:port"`
	@param port The port to resolve for, defaults to `0`
	@return A list of `DnsEntry` tables
]=]
function dns.resolve(host: string, port: number?): { DnsEntry }
	return nil :: any
end

--[=[
	Resolves a host name to a list of IP address strings.

	@param host The host to resolve, optionally as `"host:port"`
	@param port The port to resolve for, defaults to `0`
	@return A list of IP address strings
]=]
function dns.lookupAddress(host: string, port: number?): { string }
	return nil :: any
end

dns.lookup = dns.lookupAddress

--[=[
	Resolves a host name to its first IP address.

	@param host The host to resolve, optionally as `"host:port"`
	@param port The port to resolve for, defaults to `0`
	@return The first resolved IP address string
]=]
function dns.hostToIp(host: string, port: number?): string
	return nil :: any
end

dns.host_to_ip = dns.hostToIp

--[=[
	URL primitives for the `net` library

	Provides encoding and decoding of full URLs and of individual URI
	components following RFC 3986.
]=]
local url = {}

--[=[
	Encodes a string using URL encoding, leaving the RFC 3986 unreserved
	characters intact.

	@param s The string to encode
	@param binary Whether to treat the string as binary data. Defaults to false
	@return The encoded string
]=]
function url.encode(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	Decodes a percent-encoded string.

	@param s The string to decode
	@param binary Whether to treat the string as binary data. Defaults to false
	@return The decoded string
]=]
function url.decode(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	Encodes a single URI component using the exact RFC 3986 rules.

	Every byte outside the unreserved set (`A-Z a-z 0-9 - _ . ~`) becomes
	`%XX` with uppercase hex digits; a space becomes `%20`, never `+`.

	@param s The component to encode
	@param binary Whether to treat the string as binary data. Defaults to false
	@return The encoded component
]=]
function url.encodeComponent(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	Decodes a single URI component.

	Decodes `%XX` sequences; `+` is left as a literal `+` (it only means space
	in form encoding). Invalid or truncated sequences throw an error.

	@param s The component to decode
	@param binary Whether to treat the string as binary data. Defaults to false
	@return The decoded component
]=]
function url.decodeComponent(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	@class Net

	Built-in library for network access

	### Example usage

	```luau
	local net = require("@sol/net")
	local serde = require("@sol/serde")

	-- Sending a web request
	local response = net.request("https://www.google.com")
	print(response.ok)
	print(response.statusCode, response.statusMessage)
	print(response.headers)

	-- Using a JSON web API
	local response = net.request({
		url = "https://dummyjson.com/products/add",
		method = "POST",
		headers = { ["Content-Type"] = "application/json" },
		body = serde.encode("json", {
			title = "Cool Pencil",
		})
	})
	local product = serde.decode("json", response.body)
	print(product.id, "-", product.title)

	-- Starting up an http server
	net.serve(8080, function(request)
		return {
			status = 200,
			body = "Echo:\n" .. request.body,
		}
	end)

	-- Writing to a plain TCP stream
	local conn = net.tcp.connect("example.com", 80)

	conn:write("GET / HTTP/1.1\r\nHost: example.com\r\n\r\n")
	```
]=]
local net = {}

net.http = http
net.tcp = tcp
net.udp = udp
net.ws = ws
net.dns = dns
net.url = url

--[=[
	@within Net

	Sends an HTTP request using the given url and / or parameters, and returns a dictionary that describes the response received.

	Only throws an error if a miscellaneous network or I/O error occurs, never for unsuccessful status codes.

	@param config The URL or request config to use
	@return A dictionary representing the response for the request
]=]
function net.request(config: string | FetchParams): FetchResponse
	return nil :: any
end

--[=[
	@within Net
	@tag must_use

	Connects to a web socket at the given URL.

	Throws an error if the server at the given URL does not support
	web sockets, or if a miscellaneous network or I/O error occurs.

	@param url The URL to connect to
	@return A web socket handle
]=]
function net.socket(url: string): WebSocket
	return nil :: any
end

--[=[
	@within Net

	Creates an HTTP server that listens on the given `port`.

	This will ***not*** block and will keep listening for requests on the given `port`
	until the `stop` method on the returned `ServeHandle` has been called.

	@param port The port to use for the server
	@param handlerOrConfig The handler function or config to use for the server
]=]
function net.serve(port: number, handlerOrConfig: ServeHttpHandler | ServeConfig): ServeHandle
	return nil :: any
end

--[=[
	@within Net
	@tag must_use

	Encodes the given string using URL encoding.

	@param s The string to encode
	@param binary If the string should be treated as binary data and/or is not valid utf-8. Defaults to false
	@return The encoded string
]=]
function net.urlEncode(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	@within Net
	@tag must_use

	Decodes the given string using URL decoding.

	@param s The string to decode
	@param binary If the string should be treated as binary data and/or is not valid utf-8. Defaults to false
	@return The decoded string
]=]
function net.urlDecode(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	@within Net
	@tag must_use

	Encodes a single URI component using the exact RFC 3986 rules.

	Every byte outside the unreserved set (`A-Z a-z 0-9 - _ . ~`) becomes
	`%XX` with uppercase hex digits; a space becomes `%20`, never `+`.

	@param s The component to encode
	@param binary Whether to treat the string as binary data. Defaults to false
	@return The encoded component
]=]
function net.urlEncodeComponent(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	@within Net
	@tag must_use

	Decodes a single URI component.

	Decodes `%XX` sequences; `+` is left as a literal `+` (it only means space
	in form encoding). Invalid or truncated sequences throw an error.

	@param s The component to decode
	@param binary Whether to treat the string as binary data. Defaults to false
	@return The decoded component
]=]
function net.urlDecodeComponent(s: string, binary: boolean?): string
	return nil :: any
end

--[=[
	@within Net

	Resolves a host name to a list of addresses.

	Each entry is a `DnsEntry` table with `address`, `family` (`"IPv4"` or
	`"IPv6"`) and `port` fields, in resolver order with duplicates removed.

	Throws `failed to resolve host "<host>" - <cause>` when the host is
	invalid or cannot be resolved.

	@param host The host to resolve, optionally as `"host:port"`
	@param port The port to resolve for, defaults to `0`
	@return A list of `DnsEntry` tables
]=]
function net.resolve(host: string, port: number?): { DnsEntry }
	return nil :: any
end

--[=[
	@within Net

	Resolves a host name to a list of IP address strings.

	@param host The host to resolve, optionally as `"host:port"`
	@param port The port to resolve for, defaults to `0`
	@return A list of IP address strings
]=]
function net.lookupAddress(host: string, port: number?): { string }
	return nil :: any
end

net.lookup_address = net.lookupAddress

--[=[
	@within Net
	@tag must_use

	Resolves a host name to its first IP address.

	@param host The host to resolve, optionally as `"host:port"`
	@param port The port to resolve for, defaults to `0`
	@return The first resolved IP address string
]=]
function net.hostToIp(host: string, port: number?): string
	return nil :: any
end

net.host_to_ip = net.hostToIp

return net
