import { useCallback, useEffect, useMemo, useState } from "react";
import { confirm } from "@tauri-apps/plugin-dialog";
import { api, fmtBytes, fmtCount, fmtDate, thumbUrl, type CopyFolderInfo, type FolderPair, type PairDecision } from "../api";
import { useJob } from "../App";

/**
 * Folders that are (almost) the same, one pair at a time: the user looks (here, or in the file
 * manager) and keeps one. Nothing happens until 「실행」; then both folders are looked at again
 * and a pair whose folders changed meanwhile is left alone and shown again.
 */
export default function FolderPairs({ onClose }: { onClose: () => void }) {
  const { running, setRunning } = useJob();
  const [pairs, setPairs] = useState<FolderPair[] | null>(null);
  const [reviewed, setReviewed] = useState<Set<string>>(new Set());
  const [decided, setDecided] = useState<{ pair: FolderPair; keep: "a" | "b" | "both" }[]>([]);
  const [merge, setMerge] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    setPairs(null);
    Promise.all([api.folderPairs(0.9), api.foldersReviewed()])
      .then(([p, r]) => { setPairs(p); setReviewed(new Set(r)); })
      .catch((e) => setError(String(e)));
  }, []);
  useEffect(load, [load]);

  // A folder that goes in one decision is in no other pair any more (A≈B≈C).
  const gone = useMemo(() => {
    const g = new Set<string>();
    for (const d of decided) {
      if (d.keep === "both") continue;
      const f = d.keep === "a" ? d.pair.b : d.pair.a;
      g.add(`${f.volume_id}:${f.rel_dir}`);
    }
    return g;
  }, [decided]);
  const dk = (f: CopyFolderInfo) => `${f.volume_id}:${f.rel_dir}`;
  const queue = useMemo(
    () => (pairs ?? []).filter((p) => !reviewed.has(`pair:${p.key}`) && !decided.some((d) => d.pair.key === p.key) && !gone.has(dk(p.a)) && !gone.has(dk(p.b))),
    [pairs, reviewed, decided, gone],
  );
  const cur = queue[0];

  const decide = useCallback((keep: "a" | "b" | "both") => {
    if (!cur) return;
    setDecided((d) => [...d, { pair: cur, keep }]);
    if (keep === "both") api.setFolderReviewed(`pair:${cur.key}`, true).catch(() => {});
  }, [cur]);
  const undo = useCallback(() => {
    setDecided((d) => {
      const last = d[d.length - 1];
      if (last?.keep === "both") api.setFolderReviewed(`pair:${last.pair.key}`, false).catch(() => {});
      return d.slice(0, -1);
    });
  }, []);
  const openBoth = useCallback((p: FolderPair) => {
    api.openFolder(p.a.abs_path).catch((e) => setError(String(e)));
    api.openFolder(p.b.abs_path).catch((e) => setError(String(e)));
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement) return;
      if (e.key === "1") decide("a");
      else if (e.key === "2") decide("b");
      else if (e.key === "s" || e.key === "S") decide("both");
      else if (e.key === "z" || e.key === "Z") undo();
      else if ((e.key === "o" || e.key === "O") && cur) openBoth(cur);
      else if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [decide, undo, openBoth, cur, onClose]);

  const toRun = decided.filter((d) => d.keep !== "both");
  const gain = toRun.reduce((a, d) => a + d.pair.gain_bytes, 0);
  const run = async () => {
    const ok = await confirm(
      `결정한 ${fmtCount(toRun.length)}쌍을 실행합니다.\n\n` +
        "지우기로 한 폴더에서, 남는 폴더에도 있는 사진은 격리함으로 옮깁니다(남는 쪽과 비교한 뒤에만 영구 삭제됩니다). " +
        (merge ? "그 폴더에만 있던 사진은 남는 폴더로 옮깁니다. " : "그 폴더에만 있던 사진은 그 자리에 둡니다. ") +
        "\n\n실행 직전에 두 폴더를 다시 확인합니다. 탐색기에서 그 사이 바꾼 폴더는 건드리지 않고 다시 보여 드립니다. 모두 「작업 기록」에서 되돌릴 수 있습니다.",
      { title: "폴더 정리 실행", kind: "warning", okLabel: "실행", cancelLabel: "취소" },
    );
    if (!ok) return;
    const ds: PairDecision[] = toRun.map(({ pair, keep }) => {
      const [k, d] = keep === "a" ? [pair.a, pair.b] : [pair.b, pair.a];
      return { key: pair.key, keep: { volume_id: k.volume_id, rel_dir: k.rel_dir }, drop: { volume_id: d.volume_id, rel_dir: d.rel_dir }, state: pair.state };
    });
    try {
      await api.startResolvePairs(ds, merge);
      setRunning("cleanup:pairs");
      onClose();
    } catch (e) {
      setError(String(e));
    }
  };

  const side = (f: CopyFolderInfo, only: number, which: "a" | "b", p: FolderPair) => (
    <div className={`pair-side ${which}`}>
      <div className="pair-label">{which === "a" ? "A" : "B"}{which === "a" && <span className="muted small"> · 제안: 남기기</span>}</div>
      <div className="mono pair-path" title={f.abs_path}><bdi>{f.abs_path}</bdi></div>
      <div className="small">
        사진 {fmtCount(f.photos)} · 동영상 {fmtCount(f.videos)} · {fmtBytes(f.bytes)}{f.subfolders ? ` · 하위 폴더 ${fmtCount(f.subfolders)}` : ""}
      </div>
      <div className="small muted">
        {f.created ? `만든 날 ${fmtDate(f.created)} · ` : ""}{f.taken_from ? `촬영 ${fmtDate(f.taken_from)}${f.taken_to && f.taken_to !== f.taken_from ? ` ~ ${fmtDate(f.taken_to)}` : ""}` : ""}
      </div>
      <div className="small">
        {only > 0 ? <span className="warn-text">이 폴더에만 있는 사진 {fmtCount(only)}장</span> : <span className="ok-text">다른 쪽에 모두 있음</span>}
        {f.filed && <span className="pill ok"> 라이브러리에 정리됨</span>}
        {f.unreadable > 0 && <span className="bad-text"> · 열 수 없는 사진 {fmtCount(f.unreadable)}</span>}
      </div>
      <div className="row">
        <button className="btn small" onClick={() => api.openFolder(f.abs_path).catch((e) => setError(String(e)))}>탐색기에서 열기</button>
        <button className="btn primary" onClick={() => decide(which)}>{which === "a" ? "A 남기기 (1)" : "B 남기기 (2)"}</button>
      </div>
      {which === "a" && p.sample.length > 0 && (
        <div className="pair-sample">{p.sample.slice(0, 8).map((id) => <img key={id} src={thumbUrl(id)} alt="" loading="lazy" />)}</div>
      )}
    </div>
  );

  return (
    <div className="triage pairs">
      <div className="damaged-head">
        <div>
          <h2>거의 같은 폴더 — 한 쌍씩 결정</h2>
          <div className="muted small">
            같은 사진이 90% 이상인 두 폴더입니다. 직접 보고(「탐색기에서 열기」, O = 두 폴더 함께 열기) 남길 쪽을 고르세요.
            고른 것은 「실행」을 눌러야 처리됩니다. 1 = A 남기기 · 2 = B 남기기 · S = 둘 다 남기기 · Z = 방금 결정 되돌리기
          </div>
        </div>
        <button className="btn" onClick={onClose}>닫기</button>
      </div>
      {error && <div className="alert bad small">{error}</div>}
      {!pairs && <div className="muted">찾는 중…</div>}
      {pairs && !cur && <div className="alert ok">더 결정할 쌍이 없습니다.</div>}
      {cur && (
        <div className="card pair">
          <div className="pair-head">
            <b>{cur.exact ? "100% 같은 폴더" : `같은 사진 ${Math.round(cur.ratio * 100)}%`}</b>
            <span className="muted small"> · 겹치는 사진 {fmtCount(cur.shared)}장 · 한쪽을 지우면 {fmtBytes(cur.gain_bytes)} 확보</span>
            {cur.differs > 0 && <span className="warn-text small"> · 이름과 자리는 같은데 내용이 다른 사진 {fmtCount(cur.differs)}장(한쪽이 깨졌거나 편집됨 — 두 폴더를 열어 확인하세요)</span>}
            <span className="grow" />
            <span className="muted small">남은 쌍 {fmtCount(queue.length)}</span>
          </div>
          <div className="pair-sides">
            {side(cur.a, cur.only_a, "a", cur)}
            {side(cur.b, cur.only_b, "b", cur)}
          </div>
          <div className="row">
            <button className="btn" onClick={() => openBoth(cur)}>두 폴더 탐색기로 열기 (O)</button>
            <button className="btn" onClick={() => decide("both")}>둘 다 남기기 (S)</button>
            <button className="btn ghost" disabled={!decided.length} onClick={undo}>방금 결정 되돌리기 (Z)</button>
          </div>
        </div>
      )}
      <div className="pairs-foot">
        <div className="small">
          결정 {fmtCount(decided.length)}쌍 — 지울 폴더 {fmtCount(toRun.length)}개 · {fmtBytes(gain)} 확보 예정
          {decided.length > toRun.length && ` · 둘 다 남기기 ${fmtCount(decided.length - toRun.length)}`}
        </div>
        {toRun.length > 0 && (
          <div className="small pairs-list">
            {toRun.slice(-5).map(({ pair, keep }) => (
              <div key={pair.key}><span className="role-tag original">남김</span> <span className="mono">{(keep === "a" ? pair.a : pair.b).rel_dir}</span> · <span className="role-tag copy">지움</span> <span className="mono">{(keep === "a" ? pair.b : pair.a).rel_dir}</span></div>
            ))}
          </div>
        )}
        <label className="check-row small"><input type="checkbox" checked={merge} onChange={(e) => setMerge(e.target.checked)} /> 지우는 폴더에만 있던 사진은 남는 폴더로 옮기기 (권장 — 사진을 잃지 않음)</label>
        <div className="row">
          <button className="btn ghost" disabled={!decided.length} onClick={undo}>방금 결정 되돌리기 (Z)</button>
          <button className="btn danger" disabled={!toRun.length || !!running} onClick={run}>결정한 {fmtCount(toRun.length)}쌍 실행</button>
        </div>
      </div>
    </div>
  );
}
