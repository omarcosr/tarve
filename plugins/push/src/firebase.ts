// The Firebase project an Android app registers with: its google-services.json (as the
// Firebase console downloads it, parsed) or the four values FirebaseOptions takes.
import type { FirebaseWire } from "./transport";

/** The values of FirebaseOptions the Firebase console shows for an Android app. */
export interface FirebaseConfig {
  /** project_info.project_id */
  projectId: string;
  /** The project number (project_info.project_number): FCM's sender id. */
  senderId: string;
  /** client_info.mobilesdk_app_id: `1:<project number>:android:<hex>`. */
  appId: string;
  /** api_key[0].current_key */
  apiKey: string;
}

/** google-services.json, the fields the plugin reads. */
export interface GoogleServicesJson {
  project_info: { project_number: string; project_id: string };
  client: {
    client_info: { mobilesdk_app_id: string; android_client_info?: { package_name?: string } };
    api_key?: { current_key: string }[];
  }[];
}

const text = (value: unknown, name: string): string => {
  if (typeof value !== "string" || !value.trim()) throw new TypeError(`@tarve/plugin-push: firebase ${name} must be a non-empty string`);
  return value.trim();
};

/** The project as the device takes it; throws on a config that cannot register. */
export function firebaseWire(config: FirebaseConfig | GoogleServicesJson): FirebaseWire {
  if (!config || typeof config !== "object") throw new TypeError("@tarve/plugin-push: register needs options.firebase: the app's google-services.json or { projectId, senderId, appId, apiKey }");
  if ("project_info" in config) {
    const clients = (Array.isArray(config.client) ? config.client : []).flatMap(client => {
      const apiKey = client?.api_key?.[0]?.current_key;
      const appId = client?.client_info?.mobilesdk_app_id;
      if (typeof apiKey !== "string" || typeof appId !== "string" || !/:android:/.test(appId)) return [];
      const packageName = client.client_info.android_client_info?.package_name;
      return [{ ...typeof packageName === "string" && packageName ? { packageName } : {}, appId, apiKey }];
    });
    if (!clients.length) throw new TypeError("@tarve/plugin-push: google-services.json lists no Android app with an API key");
    return { projectId: text(config.project_info?.project_id, "project_info.project_id"), senderId: text(config.project_info?.project_number, "project_info.project_number"), clients };
  }
  const senderId = text(config.senderId, "senderId");
  if (!/^\d+$/.test(senderId)) throw new TypeError("@tarve/plugin-push: firebase senderId is the project number (digits)");
  return { projectId: text(config.projectId, "projectId"), senderId, clients: [{ appId: text(config.appId, "appId"), apiKey: text(config.apiKey, "apiKey") }] };
}
