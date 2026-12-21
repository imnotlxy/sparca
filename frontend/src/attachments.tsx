import {
  createContext,
  useContext,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import { defaultUrlTransform, type Components } from "react-markdown";
import {
  Download,
  FileText,
  FileArchive,
  FileImage,
  FileVideo,
  LoaderCircle,
} from "lucide-react";
import { fetchApi } from "./api";
import type { AttachmentFile } from "./activity";
import { attachmentId } from "./markdown";
import { useApp } from "./store";

const media: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  avif: "image/avif",
  mp4: "video/mp4",
  webm: "video/webm",
  mov: "video/quicktime",
};
function fileSize(size: number) {
  let unit = 0;
  const units = ["B", "KB", "MB", "GB", "TB"];
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit++;
  }
  return `${Number(size.toFixed(1))} ${units[unit]}`;
}
function Attachment({
  file,
  label,
  alt,
}: {
  file: AttachmentFile;
  label?: ReactNode;
  alt?: string;
}) {
  const session = useApp((s) => s.active);
  const [url, setUrl] = useState<string>();
  const [download, setDownload] = useState(false);
  const [size, setSize] = useState(file.size);
  const [error, setError] = useState("");
  const ext = file.name.includes(".")
    ? file.name.split(".").at(-1)!.toLowerCase()
    : "";
  const mime = Object.hasOwn(media, ext) ? media[ext] : undefined;
  const preview = !label && mime;
  const path = `sessions/${session}/files/${file.id}`;
  const Icon = mime?.startsWith("image/")
    ? FileImage
    : mime
      ? FileVideo
      : ["zip", "gz", "tar", "7z"].includes(ext)
        ? FileArchive
        : FileText;
  useEffect(() => {
    if (!preview && !download && (label || file.size !== undefined)) return;
    const abort = new AbortController();
    let href: string;
    setError("");
    const metadata = !preview && !download;
    fetchApi(path, { method: metadata ? "HEAD" : "GET", signal: abort.signal })
      .then(async (r) => {
        if (metadata) {
          const length = r.headers.get("content-length");
          if (length !== null) setSize(Number(length));
          return;
        }
        const blob = await r.blob();
        if (abort.signal.aborted) return;
        setSize(blob.size);
        href = URL.createObjectURL(
          blob.slice(0, blob.size, mime ?? "application/octet-stream"),
        );
        setUrl(href);
        if (download) {
          const link = document.createElement("a");
          link.href = href;
          link.download = file.name;
          link.click();
        }
      })
      .catch((e) => {
        if (!abort.signal.aborted) {
          setDownload(false);
          setError(String(e));
        }
      });
    return () => {
      abort.abort();
      if (href) URL.revokeObjectURL(href);
    };
  }, [path, file.name, file.size, mime, preview, download, !!label]);
  const busy = download && !url;
  return (
    <span
      className={
        label
          ? "inline-file"
          : preview && url
            ? "attachment file-preview"
            : "attachment"
      }
    >
      {url && preview && mime.startsWith("image/") && (
        <img src={url} alt={alt || file.name} />
      )}
      {url && preview && mime.startsWith("video/") && (
        <video src={url} controls aria-label={alt || file.name} />
      )}
      <a
        href={url ?? "#"}
        title={file.name}
        download={file.name}
        onClick={(e) => {
          if (!url) {
            e.preventDefault();
            setDownload(true);
          }
        }}
      >
        {label ?? (
          <>
            {!(preview && url) && <Icon className="shrink-0" />}
            <span className="min-w-0 grow">
              <b className="block truncate">{file.name}</b>
              <small>
                {[
                  !(preview && url) && ext.toUpperCase(),
                  size === undefined ? null : fileSize(size),
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
            </span>
          </>
        )}
        {busy ? <LoaderCircle className="animate-spin" /> : <Download />}
      </a>
      {error && <small role="alert">{error}</small>}
    </span>
  );
}

export function Attachments({ files }: { files?: AttachmentFile[] }) {
  return files?.length ? (
    <div className="attachments">
      {files.map((file) => (
        <Attachment key={file.id} file={file} />
      ))}
    </div>
  ) : null;
}

export const InlineFiles = createContext<
  Map<string, AttachmentFile> | undefined
>(undefined);
function useAttachment(url?: string) {
  const files = useContext(InlineFiles);
  const id = url && attachmentId(url);
  return id ? files?.get(id) : undefined;
}
export function messageUrl(url: string) {
  return attachmentId(url) ? url : defaultUrlTransform(url);
}
export const components: Components = {
  a({ href, children, node, ...props }) {
    const file = useAttachment(href);
    if (file)
      return (
        <Attachment key={file.id} file={file} label={children || file.name} />
      );
    if (href && attachmentId(href)) return <span>{children}</span>;
    return (
      <a href={href} {...props}>
        {children}
      </a>
    );
  },
  img({ src, alt, node, ...props }) {
    const file = useAttachment(typeof src === "string" ? src : undefined);
    if (file) return <Attachment key={file.id} file={file} alt={alt} />;
    if (typeof src === "string" && attachmentId(src)) return <span>{alt}</span>;
    return <img src={src} alt={alt} {...props} />;
  },
};
