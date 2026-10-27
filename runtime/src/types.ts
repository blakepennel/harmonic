export type SettingValue = string | number | boolean | null;

export interface Consent {
  plugin: string;
  endpoint: string;
  host: string;
  granted_at: string;
}

export type Option = [string | number, string, { network?: string }?];

export interface SettingField {
  key: string;
  type: 'toggle' | 'select' | 'segmented' | 'number' | 'text' | 'secret' | 'action';
  label: string;
  description?: string;
  section?: string;
  default?: SettingValue;
  options?: Option[];
  min?: number;
  max?: number;
  placeholder?: string;
  method?: string;
  /** Button text for actions. */
  button?: string;
  confirm?: string;
  visible_if?: Record<string, SettingValue | SettingValue[]>;
}

export interface EndpointDecl {
  id: string;
  purpose: string;
  data: string[];
  url?: string;
  url_setting?: string;
}

export interface Manifest {
  id: string;
  name: string;
  version: string;
  description?: string;
  authors?: string[];
  license?: string;
  homepage?: string;
  backend?: unknown;
  permissions?: {
    messages?: string[];
    attachments?: string[];
    storage?: boolean;
    downloads?: string[];
    network?: { endpoints: EndpointDecl[] };
  };
  settings?: SettingField[];
}

export interface PluginInfo {
  id: string;
  manifest: Manifest;
  enabled: boolean;
  settings: Record<string, SettingValue>;
  secrets_set: string[];
  consents: Consent[];
  endpoints: Record<string, { host: string | null }>;
}

export interface HostInfo {
  version: string;
  platform: string;
  relaunch_after_update: boolean;
}
