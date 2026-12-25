#!/usr/bin/env node
// The MCP TypeScript SDK's own OAuth client flow against a running demo app.
//
// Discovery (both metadata documents parsed with the SDK's schemas), dynamic registration with
// a `client_secret_basic` client, authorization with a scripted consent (the demo's login form,
// then the consent page's session API), the code exchange, and an MCP `initialize` and
// `tools/list` with the minted token.
//
// Not in CI: it needs a network install of the SDK. At the milestone gate:
//
//   (cd "$(mktemp -d)" && npm i --ignore-scripts @modelcontextprotocol/sdk@1.32.2 && pwd)  # → SDK_DIR
//   (cd examples/demo-app && cargo run -- serve)                                         # another shell
//   MCP_SDK_DIR=<SDK_DIR> node scripts/oauth-smoke.mjs [http://127.0.0.1:8000]
//
// Optional: SMOKE_EMAIL and SMOKE_PASSWORD (default admin@example.com / password).

import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const base = (process.argv[2] ?? 'http://127.0.0.1:8000').replace(/\/$/, '');
const email = process.env.SMOKE_EMAIL ?? 'admin@example.com';
const password = process.env.SMOKE_PASSWORD ?? 'password';
const sdkDir = process.env.MCP_SDK_DIR;
if (!sdkDir) {
  console.error('Set MCP_SDK_DIR to a folder where `npm i @modelcontextprotocol/sdk` ran.');
  process.exit(2);
}
const sdk = (path) =>
  import(pathToFileURL(join(sdkDir, 'node_modules/@modelcontextprotocol/sdk/dist/esm', path)).href);
const { Client } = await sdk('client/index.js');
const { StreamableHTTPClientTransport } = await sdk('client/streamableHttp.js');
const { UnauthorizedError } = await sdk('client/auth.js');
const { OAuthMetadataSchema, OAuthProtectedResourceMetadataSchema } = await sdk('shared/auth.js');

const step = (text) => console.log(`- ${text}`);
function check(condition, message) {
  if (!condition) throw new Error(message);
}

function noNulls(value, path = '$') {
  if (value === null) throw new Error(`${path} is null`);
  if (typeof value === 'object') for (const [key, item] of Object.entries(value)) noNulls(item, `${path}.${key}`);
}

// 1. Discovery, parsed by the SDK's own schemas.
const mcpUrl = new URL(`${base}/api/admin/mcp`);
const origin = mcpUrl.origin;
const resourceDocument = await (await fetch(`${origin}/.well-known/oauth-protected-resource/api/admin/mcp`)).json();
noNulls(resourceDocument);
const resourceMetadata = OAuthProtectedResourceMetadataSchema.parse(resourceDocument);
check(resourceMetadata.resource === mcpUrl.href, `resource is ${resourceMetadata.resource}`);
// The resource names its panel's path issuer; its metadata is path-inserted (RFC 8414 §3.1).
const issuer = resourceMetadata.authorization_servers?.[0];
check(issuer === `${origin}/admin`, `authorization_servers[0] is ${issuer}`);
const serverDocument = await (await fetch(`${origin}/.well-known/oauth-authorization-server${new URL(issuer).pathname}`)).json();
noNulls(serverDocument);
const serverMetadata = OAuthMetadataSchema.parse(serverDocument);
check(serverMetadata.issuer === issuer, `issuer is ${serverMetadata.issuer}`);
check(serverMetadata.registration_endpoint, 'registration is off on the demo');
step(`discovery: ${serverMetadata.issuer}, resource ${resourceMetadata.resource}`);

// 2. An in-memory client, as an MCP host keeps one.
const redirectUrl = 'http://127.0.0.1:53999/callback';
const memory = {};
let authorizationUrl;
const provider = {
  get redirectUrl() {
    return redirectUrl;
  },
  get clientMetadata() {
    return {
      client_name: 'backroom oauth smoke',
      redirect_uris: [redirectUrl],
      grant_types: ['authorization_code'],
      response_types: ['code'],
      token_endpoint_auth_method: 'client_secret_basic',
    };
  },
  state: () => 'smoke-state',
  clientInformation: () => memory.client,
  saveClientInformation: (client) => void (memory.client = client),
  tokens: () => memory.tokens,
  saveTokens: (tokens) => void (memory.tokens = tokens),
  redirectToAuthorization: (url) => void (authorizationUrl = url),
  saveCodeVerifier: (verifier) => void (memory.verifier = verifier),
  codeVerifier: () => memory.verifier,
};

// 3. The first connection meets the 401 and starts authorization.
const client = new Client({ name: 'backroom-oauth-smoke', version: '1.0.0' });
try {
  await client.connect(new StreamableHTTPClientTransport(mcpUrl, { authProvider: provider }));
  throw new Error('connected without signing in');
} catch (error) {
  if (!(error instanceof UnauthorizedError)) throw error;
}
check(memory.client?.client_id?.startsWith('brc_'), 'no client was registered');
check(memory.client.client_secret?.startsWith('brs_'), 'the client got no secret');
check(authorizationUrl, 'the SDK opened no consent page');
step(`registered ${memory.client.client_id}; consent page ${authorizationUrl.pathname}`);

// 4. The scripted consent: the demo's login form, then the consent page's session API.
const jar = new Map();
const keep = (response) => {
  for (const cookie of response.headers.getSetCookie()) {
    const [pair] = cookie.split(';');
    const at = pair.indexOf('=');
    jar.set(pair.slice(0, at), pair.slice(at + 1));
  }
  return response;
};
const cookies = () => [...jar].map(([name, value]) => `${name}=${value}`).join('; ');
const browse = async (path, init = {}) =>
  keep(await fetch(`${base}${path}`, { redirect: 'manual', ...init, headers: { cookie: cookies(), ...init.headers } }));

const form = await (await browse('/login')).text();
const csrf = form.match(/name="_token" value="([^"]+)"/)?.[1];
check(csrf, 'the login form has no CSRF token');
const login = await browse('/login', {
  method: 'POST',
  headers: { 'content-type': 'application/x-www-form-urlencoded' },
  body: new URLSearchParams({ _token: csrf, email, password }),
});
check(login.status === 302 || login.status === 303, `login answered ${login.status}`);
const schema = await (await browse('/admin/api/v1/schema', { headers: { accept: 'application/json' } })).json();
check(schema.actor?.oauth === true, `${email} may not connect apps`);
const session = {
  accept: 'application/json',
  'content-type': 'application/json',
  'sec-fetch-site': 'same-origin',
  'x-backroom-identity': schema.identity,
};
const query = authorizationUrl.search;
const view = await browse(`/admin/api/v1/oauth/authorize${query}`, { headers: session });
check(view.status === 200, `the consent view answered ${view.status}: ${await view.text()}`);
const decided = await browse(`/admin/api/v1/oauth/authorize${query}`, {
  method: 'POST',
  headers: session,
  body: JSON.stringify({ decision: 'allow' }),
});
const decision = await decided.json();
check(decided.status === 200 && decision.redirect, `allow answered ${decided.status}: ${JSON.stringify(decision)}`);
const answer = new URL(decision.redirect);
check(answer.searchParams.get('state') === 'smoke-state', 'the state came back changed');
check(answer.searchParams.get('iss') === issuer, `iss is ${answer.searchParams.get('iss')}`);
step('consent allowed; the redirect carries the code, state and iss');

// 5. The SDK exchanges the code (Basic authentication), then connects and lists tools.
const transport = new StreamableHTTPClientTransport(mcpUrl, { authProvider: provider });
await transport.finishAuth(answer.searchParams.get('code'));
check(memory.tokens?.access_token?.startsWith('bkrm_'), 'no token was minted');
await client.connect(new StreamableHTTPClientTransport(mcpUrl, { authProvider: provider }));
const { tools } = await client.listTools();
check(tools.length > 0, 'tools/list is empty');
step(`token minted; initialize and tools/list answered (${tools.length} tools)`);
await client.close();
console.log('OAuth smoke: ok');
