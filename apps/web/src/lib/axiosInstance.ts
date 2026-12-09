import axios from "axios";
import { getAuthToken } from "@/lib/authToken";

const api = axios.create({
  // Same-origin by default: the CasaTune server serves the web app and the API.
  // In dev, Vite proxies /api to the server (see vite.config.ts).
  baseURL: import.meta.env.VITE_API_URL || "/api",
  headers: { "Content-Type": "application/json" },
  timeout: 12000,
  withCredentials: true,
});

api.interceptors.request.use(async (config) => {
  const token = await getAuthToken();
  if (token) {
    config.headers.Authorization = `Bearer ${token}`;
  }
  return config;
});

export default api;
