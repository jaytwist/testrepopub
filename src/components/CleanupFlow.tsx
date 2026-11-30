import { useCallback, useEffect, useState } from "react";
import { confirm } from "@tauri-apps/plugin-dialog";
import { api, fmtBytes, fmtCount, type DamagedSummary, type FolderPair, type Readiness } from "../api";
import { useJob, useScope } from "../App";
import { confirmDelete } from "../deleteFlow";

/**
 * 「쉬운 것부터」: the steps that win most for the fewest decisions, in order — the index made
 * ready, damaged files, folders that are (almost) the same, bursts. Every step only suggests;
 * the user looks (here or in the file manager) and decides.
 */
export default function CleanupFlow({ onReviewDamaged, onPairs, onBursts }: {
  onReviewDamaged: () => void;
  onPairs: () => void;
  onBursts: () => void;
}) {
  const { running, setRunning, version } = useJob();
  const { scope } = useScope();
  const [ready, setReady] = useState<Readiness | null>(null);
  const [dmg, setDmg] = useState<DamagedSummary | null>(null);
  const [pairs, setPairs] = useState<FolderPair[] | null>(null);
  const [bursts, setBursts] = useState<number[] | null>(null);
  const [alone, setAlone] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    api.cleanupReadiness().then(setReady).catch(() => {});
    api.damagedSummary().then(setDmg).catch(() => {});
    api.folderPairs(0.9).then(setPairs).catch(() => setPairs([]));
    api.burstExtraIds().then(setBursts).catch(() => setBursts([]));
  }, []);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(load, [version, scope?.volume_id, scope?.dir]);
  // F5 on this page.
  useEffect(() => {
    const on = () => { if (!running) api.startRefresh().then(() => setRunning("scan")).catch(() => {}); };
    window.addEventListener("mo-refresh", on);
    return () => window.removeEventListener("mo-refresh", on);
  }, [running, setRunning]);

  const pairsGain = (pairs ?? []).reduce((a, p) => a + p.gain_bytes, 0);
  const notReady = ready ? ready.unfingerprinted + ready.unanalyzed : 0;

  const deleteDamaged = async () => {
    if (!dmg) return;
    const n = alone ? dmg.total : dmg.with_copy;
    const bytes = alone ? dmg.bytes : dmg.with_copy_bytes;
    const ok = await confirm(
      `깨진 것 같은 파일 ${fmtCount(n)}개(${fmtBytes(bytes)})를 영구 삭제합니다.\n\n` +
        (alone ? `이 중 ${fmtCount(dmg.alone)}개는 다른 곳에서 같은 사진의 복사본을 찾지 못했습니다 — 지우면 그 사진은 남지 않습니다.\n\n` : "모두 다른 곳에 같은 사진의 복사본이 있는 것입니다.\n\n") +
        "♥·원본 지정·보존 폴더의 파일은 지우지 않습니다. 격리함을 거치지 않으며 되돌릴 수 없습니다.",
      { title: "깨진 파일 지우기", kind: "error", okLabel: "영구 삭제", cancelLabel: "취소" },
    );
    if (!ok) return;
    try {
      await api.startDeleteAllDamaged(alone);
      setRunning("delete:damaged");
    } catch (e) {
      setError(String(e));
    }
  };
  const deleteBursts = async () => {
    if (!bursts?.length) return;
    try {
      if (await confirmDelete(bursts, "연사 정리", undefined, "연사", "각 연사에서 가장 잘 나온 한 장(★)은 남기고 나머지를 격리함으로 옮깁니다. 「작업 기록」에서 되돌릴 수 있습니다.")) setRunning("delete");
    } catch (e) {
      setError(String(e));
    }
  };

  const step = (n: number, title: string, done: boolean, body: React.ReactNode) => (
    <div className={`flow-step${done ? " done" : ""}`}>
      <div className="flow-num">{done ? "✓" : n}</div>
      <div className="flow-body">
        <div className="flow-title">{title}</div>
        {body}
      </div>
    </div>
  );

  return (
    <section className="card cleanup-flow">
      <div className="row-between">
        <h2>쉬운 것부터 — 결정은 모두 직접</h2>
        <span className="row">
          <span className="muted small">앱은 제안만 합니다. 직접 보고(탐색기에서도) 누른 것만 처리됩니다.</span>
          <button className="btn small" disabled={!!running} title="탐색기에서 지우거나 옮긴 것을 반영하고 숫자를 다시 셉니다 (F5)"
            onClick={() => api.startRefresh().then(() => setRunning("scan")).catch((e) => setError(String(e)))}>⟳ 새로 고침</button>
        </span>
      </div>
      {error && <div className="alert bad small">{error}</div>}
      <div className="flow-steps">
        {step(0, "준비 확인", !!ready && notReady === 0 && ready.damage_unchecked === 0, ready ? (
          <div className="small">
            {notReady === 0 ? <span className="ok-text">모든 파일을 비교할 준비가 되었습니다.</span> : (
              <>
                <span className="warn-text">아직 준비 중: 지문 {fmtCount(ready.unfingerprinted)}개 · 분석 {fmtCount(ready.unanalyzed)}장</span>
                <span className="muted"> — 백그라운드에서 계속 진행됩니다. 덜 된 파일은 아래 단계에서 아직 안 보입니다.</span>
              </>
            )}
            {ready.damage_unchecked > 0 && (
              <> · 깨짐 검사 안 한 파일 {fmtCount(ready.damage_unchecked)}개 <button className="btn small" disabled={!!running} onClick={() => api.startDamageCheck().then(() => setRunning("check:damage")).catch((e) => setError(String(e)))}>검사하기</button></>
            )}
          </div>
        ) : <span className="muted small">확인 중…</span>)}

        {step(1, "깨진 파일 한 번에", !!dmg && dmg.total === 0, dmg ? (dmg.total === 0 ? <div className="small muted">깨진 것으로 보이는 파일이 없습니다.</div> : (
          <div className="small">
            <div>깨진 것 같은 파일 <b>{fmtCount(dmg.total)}개</b> · {fmtBytes(dmg.bytes)} — 다른 곳에 같은 사진이 있는 것 {fmtCount(dmg.with_copy)}개, 없는 것 {fmtCount(dmg.alone)}개</div>
            <label className="check-row"><input type="checkbox" checked={alone} onChange={(e) => setAlone(e.target.checked)} /> 복사본이 없는 {fmtCount(dmg.alone)}개도 지우기</label>
            <div className="row">
              <button className="btn" onClick={onReviewDamaged}>먼저 훑어보기 (탐색기로 열기 가능)</button>
              <button className="btn danger" disabled={!!running || (alone ? dmg.total : dmg.with_copy) === 0} onClick={deleteDamaged}>
                {fmtCount(alone ? dmg.total : dmg.with_copy)}개 지우기
              </button>
            </div>
          </div>
        )) : <span className="muted small">확인 중…</span>)}

        {step(2, "90% 이상 같은 폴더 — 한 쌍씩", !!pairs && pairs.length === 0, pairs ? (pairs.length === 0 ? <div className="small muted">같은 사진이 90% 이상인 폴더 쌍이 없습니다.</div> : (
          <div className="small">
            <div>폴더 쌍 <b>{fmtCount(pairs.length)}개</b> · 한쪽씩 지우면 최대 {fmtBytes(pairsGain)} 확보 (100% 같은 것 {fmtCount(pairs.filter((p) => p.exact).length)}쌍 포함)</div>
            <div className="muted">큰 것부터 한 쌍씩 보여 드립니다. 두 폴더를 탐색기로 열어 보고 남길 쪽을 고르세요. 지우는 쪽에만 있던 사진은 남는 폴더로 옮깁니다.</div>
            <div className="row"><button className="btn primary" disabled={!!running} onClick={onPairs}>한 쌍씩 결정하기</button></div>
          </div>
        )) : <span className="muted small">찾는 중…</span>)}

        {step(3, "연사", !!bursts && bursts.length === 0, bursts ? (bursts.length === 0 ? <div className="small muted">정리할 연사가 없습니다.</div> : (
          <div className="small">
            <div>연사에서 베스트(★)가 아닌 컷 <b>{fmtCount(bursts.length)}장</b></div>
            <div className="row">
              <button className="btn" onClick={onBursts}>빠르게 훑어보기</button>
              <button className="btn danger" disabled={!!running} onClick={deleteBursts}>베스트만 남기고 {fmtCount(bursts.length)}장 지우기</button>
            </div>
          </div>
        )) : <span className="muted small">확인 중…</span>)}
      </div>
      {scope && <div className="small muted">작업 범위 안의 파일만 대상입니다.</div>}
    </section>
  );
}
