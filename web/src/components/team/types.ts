export interface Person {
  id: number;
  username: string;
  full_name: string;
  job_title: string;
  avatar_version: number;
  email: string;
  role_id: number;
  role: string;
  disabled: boolean;
  must_change_password: boolean;
  last_login_at: number | null;
  created_at: number;
  totp_enabled: boolean;
  active_sessions: number;
}

export interface Role {
  id: number;
  name: string;
  description: string;
  builtin: boolean;
  require_2fa: boolean;
  permissions: string[];
  users: number;
}

export interface PermDef {
  id: string;
  group: string;
  label: string;
  description: string;
  sensitive: boolean;
}

export interface RolesResponse {
  roles: Role[];
  catalogue: PermDef[];
}
