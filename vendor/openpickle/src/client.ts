import { kakaoAuthorize, exchangeKakaoCode, type KakaoConfig } from "./kakao.ts";
import { SseParser, toPickleEvent, type PickleEvent } from "./events.ts";
import type {
  ApiErrorBody,
  Character,
  EnclaveNode,
  EndPhoneCallOptions,
  ExploreSectionsScreen,
  HandoffScreen,
  HistoryDelta,
  HistoryPage,
  HistoryWindow,
  KnownScreens,
  LoginSessionIssued,
  LoginSessionRefresh,
  LogNodeSummary,
  MessageContext,
  MessageSearchScreen,
  LogStoreListings,
  LogStoreListingsRequest,
  PermissionSnapshot,
  PhoneCallTranscript,
  PhoneCodeRequested,
  Profile,
  RegisterResponse,
  ReplyTo,
  SecureAccount,
  SendMessageResponse,
  SessionRequest,
  SessionResponse,
  SharedLedger,
  SignedStatement,
  SocialScope,
  SocialSnapshot,
  StatusOk,
  SyncResponse,
  UiDefinitions,
} from "./types.ts";

export const DEFAULT_BASE_URL = "https://character-api-prod.picklemem.com";

export interface ClientProfile {
  appVersion: string;
  appBuild: string;
  platform: "ios" | "android";
  userAgent: string;
  language: string;
  languageSource: string;
  acceptLanguage: string;
  storefrontCountry: string | null;
  deviceRegion: string;
  timezone: string;
  vocabulary: string;
}

export const IOS_PROFILE: ClientProfile = {
  appVersion: "1.1.19",
  appBuild: "202611071128",
  platform: "ios",
  userAgent: "Pickle/202611071128 CFNetwork/3860.700.1 Darwin/25.6.0",
  language: "en",
  languageSource: "device_language",
  acceptLanguage: "en-US,en;q=0.9",
  storefrontCountry: "KOR",
  deviceRegion: "KR",
  timezone: "Asia/Seoul",
  vocabulary: "6d926b057792cf46",
};

export type Credentials =
  | { accessToken: string | (() => string | Promise<string>); loginSession?: never }
  | {
      loginSession: {
        token: string;
        onRotate: (refresh: LoginSessionRefresh) => void | Promise<void>;
      };
      accessToken?: never;
    }
  | { accessToken?: never; loginSession?: never };

export type PickleClientOptions = Credentials & {
  deviceId?: string;
  launchId?: string;
  profile?: Partial<ClientProfile>;
  baseUrl?: string;
  fetch?: (url: string, init: RequestInit) => Promise<Response>;
};

export interface RequestOptions {
  query?: Record<string, string | number | undefined> | URLSearchParams;
  body?: unknown;
  headers?: Record<string, string>;
  rawBody?: Uint8Array;
  auth?: "bearer" | "app" | "token" | "none";
  signal?: AbortSignal;
}

export class PickleApiError extends Error {
  readonly method: string;
  readonly path: string;
  readonly status: number;
  readonly body: unknown;
  readonly detail: string | undefined;

  constructor(method: string, path: string, status: number, body: unknown) {
    const detail = (body as Partial<ApiErrorBody> | null)?.detail;
    super(`${method} ${path} failed with ${status}${typeof detail === "string" ? `: ${detail}` : ""}`);
    this.name = "PickleApiError";
    this.method = method;
    this.path = path;
    this.status = status;
    this.body = body;
    this.detail = typeof detail === "string" ? detail : undefined;
  }
}

const ALL_SOCIAL_SCOPES = ["activity", "blocked", "friends", "invite", "requests"] as const;

interface SessionAccess {
  token: string;
  exp: number;
}

function needsRefresh(exp: number): boolean {
  return !(exp - 60 > Date.now() / 1000);
}

export class PickleClient {
  readonly baseUrl: string;
  readonly profile: ClientProfile;
  readonly deviceId: string;
  readonly launchId: string;
  private readonly credentials: Credentials;
  private readonly fetchImpl: (url: string, init: RequestInit) => Promise<Response>;
  private sessionAccess: SessionAccess | undefined;
  private sessionRotation: Promise<SessionAccess> | undefined;
  private unsavedRotation: LoginSessionRefresh | undefined;

  constructor(options: PickleClientOptions = {}) {
    this.credentials = options.loginSession
      ? { loginSession: { ...options.loginSession } }
      : options.accessToken !== undefined
        ? { accessToken: options.accessToken }
        : {};
    this.baseUrl = (options.baseUrl ?? DEFAULT_BASE_URL).replace(/\/$/, "");
    this.profile = { ...IOS_PROFILE, ...options.profile };
    this.deviceId = options.deviceId ?? crypto.randomUUID().toUpperCase();
    this.launchId = options.launchId ?? crypto.randomUUID();
    this.fetchImpl = options.fetch ?? ((url, init) => fetch(url, init));
  }

  requestPhoneCode(
    phone: string,
    options: { region?: string; carrier?: string } = {},
  ): Promise<PhoneCodeRequested> {
    return this.request("POST", "/api/login-sessions/phone-code", {
      auth: "app",
      body: { phone, region: options.region ?? this.profile.deviceRegion, carrier: options.carrier },
      headers: this.signInHeaders(),
    });
  }

  verifyPhoneCode(pendingId: string, code: string): Promise<LoginSessionIssued> {
    return this.request("POST", "/api/login-sessions", {
      auth: "app",
      body: { pending_id: pendingId, code, kind: "phone_code" },
      headers: this.signInHeaders(),
    });
  }

  requestKakaoAuthorizeUrl(config?: KakaoConfig) {
    return kakaoAuthorize(config);
  }

  exchangeKakaoCode(code: string, verifier: string, config?: KakaoConfig): Promise<string> {
    return exchangeKakaoCode(this.fetchImpl, code, verifier, config);
  }

  loginWithKakaoIdToken(idToken: string): Promise<LoginSessionIssued> {
    return this.request("POST", "/api/login-sessions", {
      auth: "app", body: { provider: "kakao", kind: "id_token", id_token: idToken },
      headers: this.signInHeaders(), signal: AbortSignal.timeout(30_000),
    });
  }

  refreshLoginSession(loginSessionToken: string): Promise<LoginSessionRefresh> {
    return this.request("POST", "/api/login-sessions/refresh", {
      auth: "app",
      body: { login_session_token: loginSessionToken },
      headers: { ...this.signInHeaders(), "X-Pickle-Login-Session-Rotation": "1" },
    });
  }

  registerAccount(): Promise<RegisterResponse> {
    return this.request("POST", "/api/account/register", {
      headers: {
        "X-Pickle-Onboarding-Flow": "4",
        "X-Client-Timezone": this.profile.timezone,
        "X-Pickle-Reported-Language": this.profile.language,
      },
    });
  }

  startSession(overrides: Partial<SessionRequest> = {}): Promise<SessionResponse> {
    const body: SessionRequest = {
      bgm_library: [],
      app_version: this.profile.appVersion,
      vocabulary: this.profile.vocabulary,
      rig_ready: true,
      client_connect_id: crypto.randomUUID(),
      room_demand: "none",
      platform: this.profile.platform,
      app_build: this.profile.appBuild,
      device_memory_bytes: 12262113280,
      establishment_aware: true,
      world_ready: false,
      ...overrides,
    };
    return this.request("POST", "/api/session", {
      body,
      headers: { "X-Client-Timezone": this.profile.timezone },
    });
  }

  sync(): Promise<SyncResponse> {
    return this.request("GET", "/api/sync");
  }

  getHistory(roomId: string): Promise<HistoryWindow> {
    return this.request("GET", `/api/rooms/${encodeURIComponent(roomId)}/history`);
  }

  getHistoryDelta(roomId: string, options: { afterSeq: number; limit?: number }): Promise<HistoryDelta> {
    return this.request("GET", `/api/rooms/${encodeURIComponent(roomId)}/history/delta`, {
      query: { after_seq: options.afterSeq, limit: options.limit ?? 500 },
    });
  }

  getHistoryPage(roomId: string, options: { beforeSeq: number; limit?: number }): Promise<HistoryPage> {
    return this.request("GET", `/api/rooms/${encodeURIComponent(roomId)}/history/page`, {
      query: { limit: options.limit ?? 250, before_seq: options.beforeSeq },
    });
  }

  async *history(roomId: string, options: { afterSeq?: number; limit?: number } = {}): AsyncGenerator<HistoryDelta> {
    let afterSeq = options.afterSeq ?? 0;
    for (;;) {
      const page = await this.getHistoryDelta(roomId, { afterSeq, limit: options.limit });
      yield page;
      if (!page.has_more || page.next_after <= afterSeq) return;
      afterSeq = page.next_after;
    }
  }

  async sendMessage(
    roomId: string,
    text: string,
    options: { clientMsgId?: string; inCall?: boolean; context?: MessageContext; replyTo?: ReplyTo } = {},
  ): Promise<SendMessageResponse & { client_msg_id: string }> {
    const clientMsgId = options.clientMsgId ?? crypto.randomUUID();
    const response = await this.request<SendMessageResponse>(
      "POST",
      `/api/rooms/${encodeURIComponent(roomId)}/messages`,
      {
        body: {
          text,
          client_msg_id: clientMsgId,
          in_call: options.inCall ?? false,
          context: options.context,
          reply_to: options.replyTo ?? undefined,
        },
      },
    );
    return { ...response, client_msg_id: clientMsgId };
  }

  markRead(roomId: string, seq: number): Promise<StatusOk> {
    return this.request("PUT", `/api/rooms/${encodeURIComponent(roomId)}/read`, {
      body: { seq, device_id: this.deviceId },
    });
  }

  getPhoneCall(callId: string): Promise<PhoneCallTranscript> {
    return this.request("GET", `/api/phone-calls/${encodeURIComponent(callId)}`);
  }

  endPhoneCall(
    callId: string,
    options: EndPhoneCallOptions = {},
  ): Promise<StatusOk> {
    return this.request("POST", "/api/actions", {
      body: {
        action_id: options.actionId ?? crypto.randomUUID(),
        in_call: options.inCall ?? false,
        payload: { call_id: callId },
        kind: "end_phone_call",
      },
    });
  }

  async *events(options: { signal?: AbortSignal } = {}): AsyncGenerator<PickleEvent> {
    const response = await this.send("GET", "/api/events", {
      headers: { Accept: "text/event-stream" },
      signal: options.signal,
    });
    if (!response.body) return;
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    const parser = new SseParser();
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) return;
        for (const frame of parser.push(value)) {
          const delayMs = frame.retry;
          if (delayMs !== undefined && Number.isSafeInteger(delayMs)) yield { event: "retry", delayMs };
          const event = toPickleEvent(frame);
          if (event) yield event;
        }
      }
    } finally {
      await reader.cancel().catch(() => {});
    }
  }

  async getAttachmentThumbnail(path: string): Promise<{ bytes: Uint8Array; contentType: string }> {
    const encoded = path.split("/").map(encodeURIComponent).join("/");
    const response = await this.send("GET", `/api/attachments/${encoded}/thumbnail`, { auth: "token" });
    return {
      bytes: new Uint8Array(await response.arrayBuffer()),
      contentType: response.headers.get("content-type") ?? "",
    };
  }

  async getAttachment(path: string): Promise<{ bytes: Uint8Array; contentType: string }> {
    const response = await this.getAttachmentResponse(path);
    return {
      bytes: new Uint8Array(await response.arrayBuffer()),
      contentType: response.headers.get("content-type") ?? "",
    };
  }

  getAttachmentResponse(path: string, options: Pick<RequestOptions, "signal"> = {}): Promise<Response> {
    const encoded = path.split("/").map(encodeURIComponent).join("/");
    return this.send("GET", `/api/attachments/${encoded}`, { auth: "token", signal: options.signal });
  }

  getCharacter(): Promise<Character> {
    return this.request("GET", "/api/character");
  }

  getProfile(region = this.profile.deviceRegion): Promise<Profile> {
    return this.request("GET", "/api/profile", { query: { region } });
  }

  getSocialSnapshot<S extends SocialScope = (typeof ALL_SOCIAL_SCOPES)[number]>(
    scopes: readonly S[] = ALL_SOCIAL_SCOPES as unknown as S[],
  ): Promise<SocialSnapshot<S>> {
    return this.request("GET", "/api/social/snapshot", { query: { scopes: scopes.join(",") } });
  }

  getScreen<K extends keyof KnownScreens>(kind: K): Promise<KnownScreens[K]>;
  getScreen(kind: string, query?: RequestOptions["query"]): Promise<unknown>;
  getScreen(kind: string, query?: RequestOptions["query"]): Promise<unknown> {
    return this.request("GET", `/api/screens/${encodeURIComponent(kind)}`, { query });
  }

  searchMessages(query: string): Promise<MessageSearchScreen> {
    return this.request("GET", "/api/screens/message-search", { query: { query } });
  }

  async getHandoff(name: string): Promise<HandoffScreen> {
    const screen = await this.request<HandoffScreen>("GET", "/api/screens/handoff", { query: { name } });
    if (screen !== null && typeof screen === "object" && !Array.isArray(screen)) {
      if (screen.plan_blocks === undefined) screen.plan_blocks = [];
      if (screen.log_entries === undefined) screen.log_entries = [];
      if (screen.log_nodes === undefined) screen.log_nodes = [];
    }
    return screen;
  }

  getExploreSections(): Promise<ExploreSectionsScreen> {
    return this.request("GET", "/api/screens/explore-sections");
  }

  reportOfferImpressions(offerIds: string[]): Promise<Record<string, never>> {
    return this.request("POST", "/api/offers/impressions", { body: { offer_ids: offerIds } });
  }

  reportPermissions(snapshots: PermissionSnapshot[]): Promise<StatusOk> {
    return this.request("PUT", "/api/device/permissions", {
      body: { device_id: this.deviceId, snapshots },
    });
  }

  requestLocationToken(): Promise<Record<string, unknown>> {
    return this.request("POST", "/api/device/location/token", { body: { device_id: this.deviceId } });
  }

  getUiDefinitions(): Promise<UiDefinitions> {
    return this.request("GET", "/api/ui-definitions", {
      auth: "none",
      headers: { "X-Pickle-Vocabulary": this.profile.vocabulary, "X-Client-Platform": this.profile.platform },
    });
  }

  getSecureAccount(): Promise<SecureAccount> {
    return this.request("GET", "/api/secure/account");
  }

  getEnclaveNodes(nonce = randomNonce()): Promise<{ nodes: EnclaveNode[] }> {
    return this.request("GET", "/api/secure/nodes", { query: { nonce } });
  }

  getNodeStatus(node: string, nonce = randomNonce()): Promise<{ head: SignedStatement }> {
    return this.request("POST", `/api/secure/nodes/${encodeURIComponent(node)}/status`, { body: { nonce } });
  }

  getLogNodes(): Promise<{ nodes: LogNodeSummary[] }> {
    return this.request("GET", "/api/secure/log/nodes");
  }

  getLogStoreListings(request: LogStoreListingsRequest): Promise<LogStoreListings> {
    return this.request("POST", "/api/secure/log/store/listings", { body: request });
  }

  getSharedLedger(): Promise<SharedLedger> {
    return this.request("GET", "/api/secure/ledger");
  }

  getTransfers(): Promise<{ transfers: unknown[] }> {
    return this.request("GET", "/api/secure/transfers");
  }

  async request<T>(method: string, path: string, options: RequestOptions = {}): Promise<T> {
    const response = await this.send(method, path, options);
    const text = await response.text();
    return (text === "" ? {} : JSON.parse(text)) as T;
  }

  async send(method: string, path: string, options: RequestOptions = {}): Promise<Response> {
    const headers: Record<string, string> = {
      Accept: "*/*",
      "Accept-Language": this.profile.acceptLanguage,
      "User-Agent": this.profile.userAgent,
      Pragma: "no-cache",
      "Cache-Control": "no-cache",
    };
    const auth = options.auth ?? "bearer";
    let usesClientBearer = auth === "bearer" || auth === "token";
    if (auth === "bearer" || auth === "app") Object.assign(headers, this.identityHeaders());
    if (options.body !== undefined) headers["Content-Type"] = "application/json";
    if (options.rawBody !== undefined && !headers["Content-Type"]) headers["Content-Type"] = "application/octet-stream";
    for (const [name, value] of Object.entries(options.headers ?? {})) {
      const lower = name.toLowerCase();
      if (lower === "authorization") usesClientBearer = false;
      const existing = Object.keys(headers).find((key) => key.toLowerCase() === lower);
      if (existing !== undefined) delete headers[existing];
      headers[name] = value;
    }

    const query = queryString(options.query);
    const separator = query === "" ? "" : path.includes("?") ? "&" : "?";
    const url = this.baseUrl + path + separator + query;
    const body = options.rawBody !== undefined ? options.rawBody : options.body === undefined ? undefined : JSON.stringify(options.body);
    const { signal } = options;
    const execute = async (token?: string) => {
      signal?.throwIfAborted();
      const response = await this.fetchImpl(url, {
        method,
        headers: token === undefined ? headers : { ...headers, Authorization: `Bearer ${token}` },
        body,
        signal,
      });
      if (!response.ok) {
        const text = await response.text();
        let errorBody: unknown = text;
        try {
          errorBody = JSON.parse(text);
        } catch {}
        throw new PickleApiError(method, path, response.status, errorBody);
      }
      return response;
    };

    signal?.throwIfAborted();
    if (!usesClientBearer) return execute();
    const { accessToken, loginSession } = this.credentials;
    if (!loginSession) {
      if (accessToken === undefined) throw new Error("this client is signed out; give it credentials first");
      return execute(typeof accessToken === "function" ? await accessToken() : accessToken);
    }

    const access = await this.getSessionAccess(loginSession);
    try {
      return await execute(access.token);
    } catch (error) {
      if (!(error instanceof PickleApiError && error.status === 401 && error.detail === "token_expired")) throw error;
      if (this.sessionAccess === access) this.sessionAccess = undefined;
      signal?.throwIfAborted();
      return execute((await this.getSessionAccess(loginSession)).token);
    }
  }

  private signInHeaders(): Record<string, string> {
    return {
      "X-Pickle-Onboarding-Flow": "4",
      "X-Pickle-Sign-In-Flow": "2",
      "X-Client-Timezone": this.profile.timezone,
      "X-Client-Platform": this.profile.platform,
    };
  }

  private getSessionAccess(session: NonNullable<Credentials["loginSession"]>): Promise<SessionAccess> {
    if (this.sessionRotation) return this.sessionRotation;
    if (this.sessionAccess && !needsRefresh(this.sessionAccess.exp)) return Promise.resolve(this.sessionAccess);
    this.sessionRotation = Promise.resolve()
      .then(() => this.rotateSession(session))
      .finally(() => { this.sessionRotation = undefined; });
    return this.sessionRotation;
  }

  private async rotateSession(session: NonNullable<Credentials["loginSession"]>): Promise<SessionAccess> {
    this.sessionAccess = undefined;
    for (;;) {
      const retained = this.unsavedRotation;
      const refresh = retained ?? await this.refreshLoginSession(session.token);
      session.token = refresh.login_session_token;
      this.unsavedRotation = refresh;
      await session.onRotate(refresh);
      this.unsavedRotation = undefined;
      const token = refresh.login_session_jwt;
      const { exp } = decodeAccessToken(token);
      if (retained && needsRefresh(exp)) continue;
      return (this.sessionAccess = { token, exp });
    }
  }

  private identityHeaders(): Record<string, string> {
    const headers: Record<string, string> = {
      "X-Client-Version": this.profile.appVersion,
      "X-Client-Build": this.profile.appBuild,
      "X-Client-Launch-Id": this.launchId,
      "X-Pickle-Language": this.profile.language,
      "X-Pickle-Language-Source": this.profile.languageSource,
      "X-Pickle-Device-Region": this.profile.deviceRegion,
      "X-Pickle-Store-Country-Resolved": String(this.profile.storefrontCountry !== null),
    };
    if (this.profile.storefrontCountry !== null) {
      headers["X-Pickle-Storefront-Country"] = this.profile.storefrontCountry;
    }
    return headers;
  }
}

function queryString(query: RequestOptions["query"]): string {
  const pairs = query instanceof URLSearchParams ? [...query] : Object.entries(query ?? {});
  return pairs
    .filter((entry): entry is [string, string | number] => entry[1] !== undefined)
    .map(([key, value]) => `${encodeURIComponent(key)}=${encodeURIComponent(value).replace(/%2C/g, ",")}`)
    .join("&");
}

export function randomNonce(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function decodeAccessToken(token: string): {
  sub: string;
  sid: string;
  iat: number;
  exp: number;
  sexp: number;
  [claim: string]: unknown;
} {
  const payload = token.replace(/^Bearer\s+/i, "").split(".")[1];
  if (!payload) throw new Error("not a JWT");
  const bytes = Uint8Array.from(atob(payload.replace(/-/g, "+").replace(/_/g, "/")), (byte) => byte.charCodeAt(0));
  return JSON.parse(new TextDecoder().decode(bytes));
}
