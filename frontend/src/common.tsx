import type { ReactNode, FormEvent } from "react";
import { ChevronDown, Ellipsis, Trash2 } from "lucide-react";
import { Dialog, DialogContent, DialogTitle } from "./ui/dialog";
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from "./ui/dropdown-menu";
import { Button } from "./ui/button";
import { close, show, update, useApp, useT } from "./store";

export const actionLabels = (t: ReturnType<typeof useT>) => ({
  create_issue: t("Create issue", "创建 Issue"),
  create_pr: t("Create PR", "创建 PR"),
  comment_issue: t("Comment on issue", "评论 Issue"),
  comment_pr: t("Comment on PR", "评论 PR"),
  push: t("Push branch", "推送分支"),
});

export function Logo({ size = 26 }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      fill="var(--primary)"
      aria-hidden
    >
      <path d="M15 1v19H3L15 1Zm3 4 11 15H18Z" />
      <path d="M1 23h30l-4 5a5 5 0 0 1-4 2H9a5 5 0 0 1-4-2Z" />
    </svg>
  );
}
export function Form({
  title,
  children,
  onSave,
  action,
}: {
  title: string;
  children: ReactNode;
  onSave: (data: FormData) => void;
  action?: string;
}) {
  const t = useT();
  function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    onSave(
      new FormData(e.currentTarget, (e.nativeEvent as SubmitEvent).submitter),
    );
  }
  return (
    <Dialog open onOpenChange={close}>
      <DialogContent
        aria-describedby={undefined}
        className="overflow-auto rounded-2xl"
      >
        <DialogTitle>{title}</DialogTitle>
        <form onSubmit={submit} className="stack">
          {children}
          <div className="row justify-end mt-2">
            <Button type="button" variant="outline" onClick={close}>
              {t("Cancel", "取消")}
            </Button>
            <Button>{action || t("Save", "保存")}</Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
export function GitIdentityForm({ onSend }: { onSend?: () => void }) {
  const t = useT();
  const identity = useApp((s) => s.gitIdentity);
  return (
    <Form
      title={t("Git commit identity", "Git 提交身份")}
      action={onSend && t("Save and send", "保存并发送")}
      onSave={(data) => {
        const name = String(data.get("name")).trim();
        const email = String(data.get("email")).trim();
        update({ gitIdentity: { name, email } });
        close();
        onSend?.();
      }}
    >
      <p>
        {t(
          "Git records this name and email in commits across all sessions.",
          "所有会话的 Git 提交都会记录此用户名和邮箱。",
        )}
      </p>
      <label>
        {t("User name", "用户名")}
        <input
          name="name"
          required
          pattern={String.raw`(?=.*\S)[^<>\p{Cc}]+`}
          defaultValue={identity?.name}
        />
      </label>
      <label>
        {t("Email", "邮箱")}
        <input
          name="email"
          type="email"
          required
          defaultValue={identity?.email}
        />
      </label>
    </Form>
  );
}
export function Remove({
  name,
  onRemove,
  disabled = false,
}: {
  name: string;
  onRemove: () => void;
  disabled?: boolean;
}) {
  const t = useT();
  const label = t("Delete", "删除");
  return (
    <Button
      size="icon-sm"
      variant="ghost"
      disabled={disabled}
      title={label}
      onClick={() =>
        show(
          <Form
            title={label}
            action={label}
            onSave={() => {
              onRemove();
              close();
            }}
          >
            {name}?
          </Form>,
        )
      }
    >
      <Trash2 />
    </Button>
  );
}
export function Menu({
  label,
  items,
}: {
  label?: ReactNode;
  items: [ReactNode, () => void][];
}) {
  const t = useT();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          title={label ? undefined : t("More", "更多")}
          variant="ghost"
          size={label ? "sm" : "icon-sm"}
        >
          {label ? (
            <>
              {label}
              <ChevronDown />
            </>
          ) : (
            <Ellipsis />
          )}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        collisionBoundary={document.getElementById("root")}
      >
        {items.map(([text, act], i) => (
          <DropdownMenuItem key={i} onSelect={act}>
            {text}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
export function Title({
  title,
  children,
}: {
  title: string;
  children?: ReactNode;
}) {
  return (
    <div className="row justify-between mb-6">
      <h1>{title}</h1>
      {children}
    </div>
  );
}
