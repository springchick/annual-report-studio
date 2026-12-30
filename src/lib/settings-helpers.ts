import type { AppSettings } from "./types";

export interface ProviderPreset {
  baseUrl: string;
  model: string;
  fastModel: string;
  label: string;
}

export const PROVIDER_PRESETS: Record<
  Exclude<AppSettings["llm_provider"], "none">,
  ProviderPreset
> = {
  deepseek: {
    baseUrl: "https://api.deepseek.com/v1",
    model: "deepseek-flash",
    fastModel: "deepseek-flash",
    label: "DeepSeek API（按量付费）",
  },
  gemini_api_key: {
    baseUrl: "https://generativelanguage.googleapis.com/v1beta",
    model: "gemini-3.8-flash",
    fastModel: "gemini-3.8-flash",
    label: "Google AI Studio Gemini API Key",
  },
  openai_compatible: {
    baseUrl: "https://api.openai.com/v1",
    model: "gpt-4o-mini",
    fastModel: "gpt-4o-mini",
    label: "OpenAI 兼容网关",
  },
};

export function applyProviderSwitch(
  settings: AppSettings,
  nextProvider: AppSettings["llm_provider"],
): AppSettings {
  if (nextProvider === "none") {
    return { ...settings, llm_provider: "none" };
  }
  const preset = PROVIDER_PRESETS[nextProvider];
  return {
    ...settings,
    llm_provider: nextProvider,
    llm_base_url: preset.baseUrl,
    llm_model: preset.model,
    llm_fast_model: preset.fastModel,
  };
}

export function applyApiKeyAutoDetect(settings: AppSettings, nextKey: string): AppSettings {
  const trimmed = nextKey.trim();
  if (settings.llm_provider === "none" && trimmed.length > 0) {
    const inferred: AppSettings["llm_provider"] = trimmed.startsWith("AIza")
      ? "gemini_api_key"
      : "deepseek";
    const preset = PROVIDER_PRESETS[inferred];
    return {
      ...settings,
      llm_provider: inferred,
      llm_api_key: nextKey,
      llm_base_url: preset.baseUrl,
      llm_model: preset.model,
      llm_fast_model: preset.fastModel,
    };
  }
  return {
    ...settings,
    llm_api_key: nextKey,
  };
}

export function hasEffectiveLlmConfig(settings: AppSettings | null | undefined): boolean {
  if (!settings) return false;
  if (settings.dev_env_fallback_active) return true;
  return settings.llm_provider !== "none" && settings.llm_api_key.trim().length > 0;
}
