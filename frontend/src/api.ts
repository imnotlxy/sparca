export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}
export async function fetchApi(
  path: string,
  options: RequestInit = {},
): Promise<Response> {
  const response = await fetch(`/api/${path}`, {
    ...options,
    headers: {
      "X-Sparca": "1",
      "Content-Type": "application/json",
      ...options.headers,
    },
  });
  if (!response.ok) {
    const text = await response.text();
    throw new ApiError(
      response.status,
      response.headers.get("Content-Type")?.startsWith("application/json")
        ? JSON.parse(text).error
        : text || response.statusText,
    );
  }
  return response;
}
export async function api<T>(path: string, options?: RequestInit): Promise<T> {
  return (await fetchApi(path, options)).json();
}
