// Demo data so the UI renders fully in a plain browser (no Tauri backend).
import type {
  AppState,
  CloudProviderInfo,
  CloudProvidersResponse,
  EngineHealth,
  ModelsResponse,
  TtsStatus,
  TtsVoicesResponse,
} from "./api";

export const GEMINI_DATA_WARNING =
  "Warning: on the free tier, Google may use your prompts and screen images to improve its products. That matters because the images are your screen.";

export const GEMINI_QUOTA_NOTE =
  "Gemini free limits are counted per Google project. Two keys from the same project share one limit, so backups will not add quota. To get more free use, each key needs its own project in Google AI Studio.";

export const DEMO_STATE: AppState = {
  version: "0.1.0",
  status: "idle",
  teach_mode: false,
  engine: { running: true, ready: true, backend: "mock", error: null },
  permissions: { accessibility: true, screen: true, microphone: true },
  extension: { connected: false },
  settings: {
    always_on_top: true,
    confirm_mode: "risky",
    blocklist: [
      "1Password",
      "Keychain Access",
      "Passwords",
      "Terminal",
      "System Settings",
    ],
    panel_width: 430,
    voice_enabled: true,
    max_steps: 25,
    fast_mode: false,
    model_mode: "local",
    active_local: "qwen3-vl-8b",
    active_provider: "",
    active_cloud_model: "",
    cloud_ack: false,
    cloud_keys: [
      {
        id: "k1",
        provider: "gemini",
        name: "Gemini – work",
        last4: "9f2a",
        enabled: true,
        created_at: "1767000000",
      },
      {
        id: "k2",
        provider: "gemini",
        name: "Gemini – backup",
        last4: "41cd",
        enabled: true,
        created_at: "1767000100",
      },
    ],
    cloud_tests: {},
    custom_cloud: { base_url: "", model: "" },
    setup_done: true,
    hold_key: "cmd",
    hide_icon: false,
    tts_voice: "af_bella",
    tts_muted: false,
  },
  update: { available: false, version: null, url: null, notes: "" },
};

export const DEMO_TTS_VOICES: TtsVoicesResponse = {
  default: "af_bella",
  voices: [
    { id: "af_bella", label: "Bella", description: "American female, warm", language: "en-us", rate: 1.0 },
    { id: "am_michael", label: "Michael", description: "American male, calm", language: "en-us", rate: 1.0 },
    { id: "bf_emma", label: "Emma", description: "British female", language: "en-gb", rate: 1.0 },
    { id: "am_onyx", label: "Onyx", description: "American male, deep", language: "en-us", rate: 1.0 },
    {
      id: "bm_george",
      label: "George (Jarvis-style)",
      description: "British male, formal. Jarvis-style calm, formal tone at a slower rate.",
      language: "en-gb",
      rate: 0.9,
    },
  ],
};

export const DEMO_TTS_STATUS: TtsStatus = {
  ready: true,
  loading: false,
  mode: "kokoro",
  model: "kokoro-v1.0",
  voices: ["af_bella", "am_michael", "bf_emma", "am_onyx", "bm_george"],
  error: null,
  progress: null,
  max_text_chars: 4000,
};

export const DEMO_HEALTH: EngineHealth = {
  ok: true,
  version: "0.1.0",
  hardware: {
    arch: "arm64",
    apple_silicon: true,
    ram_gb: 16,
    chip: "Apple M2 Pro",
  },
  backend: { name: "mock", ready: true, error: null },
};

export const DEMO_MODELS: ModelsResponse = {
  backend: { name: "mock", ready: true, error: null },
  active: {
    vision: "qwen3-vl-8b",
    fast: "qwen3-vl-4b",
    planner: "qwen3.5-4b",
    stt: "whisper-small",
  },
  catalog: [
    {
      id: "qwen3-vl-8b",
      name: "Qwen3-VL 8B Instruct",
      kind: "vision",
      size_gb: 6.8,
      installed: true,
      recommended: true,
      description:
        "Best accuracy on normal Mac apps. Primary model for seeing the screen and acting.",
      license: "Apache-2.0",
    },
    {
      id: "qwen3-vl-4b",
      name: "Qwen3-VL 4B Instruct",
      kind: "fast",
      size_gb: 6.1,
      installed: true,
      recommended: false,
      description: "About twice as fast, with close accuracy. Good for a live feel.",
      license: "Apache-2.0",
    },
    {
      id: "qwen3.5-4b",
      name: "Qwen 3.5 4B",
      kind: "planner",
      size_gb: 3.3,
      installed: false,
      recommended: true,
      description: "Small text model that breaks a request into a short step plan.",
      license: "Apache-2.0",
    },
    {
      id: "whisper-small",
      name: "Whisper Small",
      kind: "stt",
      size_gb: 0.5,
      installed: false,
      recommended: true,
      description: "Local speech-to-text for voice control. Audio never leaves your Mac.",
      license: "MIT",
    },
  ],
  pull: { id: null, state: "idle", progress: 0, message: "" },
};

const DEMO_PROVIDER_LIST: CloudProviderInfo[] = [
  {
    id: "gemini",
    label: "Google Gemini",
    short: "Gemini",
    key_url: "https://aistudio.google.com/apikey",
    docs_url: "https://ai.google.dev/gemini-api/docs/computer-use",
    base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
    models: [
      { id: "gemini-3.8-flash", label: "Gemini 3.8 Flash", recommended: true },
      { id: "gemini-3.6-flash", label: "Gemini 3.6 Flash" },
      { id: "gemini-3.5-flash-lite", label: "Gemini 3.5 Flash-Lite" },
      { id: "gemini-3.1-flash-lite", label: "Gemini 3.1 Flash-Lite" },
    ],
    model_editable: true,
    model_placeholder: "gemini-3.8-flash",
    vision: {
      images: true,
      verified: "docs",
      note: "Gemini models take images and screenshots as input.",
    },
    screen_control: {
      supported: true,
      how: "json_prompt",
      note: "Sidekick sends the screen image and asks for one JSON action. Google also has a native Computer Use tool.",
    },
    free_tier: {
      available: true,
      note: "Free tier, no card. Limits are per Google project and are shown in Google AI Studio.",
    },
    data_warning: GEMINI_DATA_WARNING,
    quota_scope: "project",
    quota_note: GEMINI_QUOTA_NOTE,
    custom: false,
  },
  {
    id: "groq",
    label: "Groq",
    short: "Groq",
    key_url: "https://console.groq.com/keys",
    docs_url: "https://console.groq.com/docs/vision",
    base_url: "https://api.groq.com/openai/v1",
    models: [
      { id: "qwen/qwen3.8-27b", label: "Qwen3.8 27B (vision)", recommended: true },
    ],
    model_editable: true,
    model_placeholder: "qwen/qwen3.8-27b",
    vision: {
      images: true,
      verified: "docs",
      note: "Up to 3 images per request. Each image counts as about 2,048 input tokens.",
    },
    screen_control: {
      supported: true,
      how: "json_prompt",
      note: "Sidekick sends the screen image and asks for one JSON action.",
    },
    free_tier: {
      available: true,
      note: "Free tier: small limits (about 10–30 requests a minute and 100–1,000 a day; one image uses about 2,048 tokens). Limits change; check the Groq Console.",
    },
    data_warning: "",
    quota_scope: "account",
    quota_note: "",
    custom: false,
  },
  {
    id: "openai",
    label: "OpenAI (API key)",
    short: "OpenAI",
    key_url: "https://platform.openai.com/api-keys",
    docs_url: "https://developers.openai.com/api/docs/guides/images-vision",
    base_url: "https://api.openai.com/v1",
    models: [],
    model_editable: true,
    model_placeholder: "Type or fetch a model name",
    vision: {
      images: true,
      verified: "docs",
      note: "Vision models accept image data URLs. Run Test key to check your account and model.",
    },
    screen_control: {
      supported: true,
      how: "responses_tool",
      note: "OpenAI has a computer-use tool in the Responses API. Sidekick sends screenshots to Chat Completions with JSON prompts. Test key checks if your model takes images.",
    },
    free_tier: {
      available: false,
      note: "No free API tier; needs paid API credits. A ChatGPT or Codex subscription is not an API key, and Codex sign-in tokens are not supported.",
    },
    data_warning: "",
    quota_scope: "account",
    quota_note: "",
    custom: false,
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    short: "OpenRouter",
    key_url: "https://openrouter.ai/settings/keys",
    docs_url: "https://openrouter.ai/docs/features/vision",
    base_url: "https://openrouter.ai/api/v1",
    models: [
      {
        id: "nvidia/nemotron-3.5-super-vl:free",
        label: "Nemotron 3.5 Super VL (free)",
        recommended: true,
      },
      { id: "google/gemma-4-31b-it:free", label: "Gemma 4 31B (free)" },
      { id: "google/gemma-4-26b-a4b-it:free", label: "Gemma 4 26B A4B (free)" },
      {
        id: "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
        label: "Nemotron 3 Nano Omni (free)",
      },
      { id: "particle-ai/particle-1:free", label: "Particle-1 (free)" },
    ],
    model_editable: true,
    model_placeholder: "model-name:free",
    vision: {
      images: true,
      verified: "docs",
      note: "Image input by data URL. Free model availability changes often.",
    },
    screen_control: {
      supported: true,
      how: "json_prompt",
      note: "Sidekick sends the screen image and asks for one JSON action.",
    },
    free_tier: {
      available: true,
      note: "Free models: 20 requests a minute and 50 a day across all free models (1,000 a day after buying 10 credits). Models rotate.",
    },
    data_warning: "",
    quota_scope: "account",
    quota_note: "",
    custom: false,
  },
  {
    id: "custom",
    label: "Other (OpenAI-compatible)",
    short: "Other",
    key_url: "",
    docs_url: "",
    base_url: "",
    models: [],
    model_editable: true,
    model_placeholder: "model name",
    vision: {
      images: null,
      verified: "unknown",
      note: "Depends on the service. Run Test key to check image input.",
    },
    screen_control: {
      supported: null,
      how: "json_prompt",
      note: "Sidekick sends OpenAI-style chat requests with an image data URL.",
    },
    free_tier: {
      available: null,
      note: "Depends on the service.",
    },
    data_warning: "",
    quota_scope: "unknown",
    quota_note: "",
    custom: true,
  },
];

export const DEMO_PROVIDERS: CloudProvidersResponse = {
  providers: DEMO_PROVIDER_LIST,
};
