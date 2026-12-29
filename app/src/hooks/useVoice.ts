// Push-to-talk voice input: records one clip with MediaRecorder while the icon
// is held, then sends the whole clip to the local speech-to-text engine once on
// release. On release the transcript is handed to onFinal (which sends the task).
import { useCallback, useEffect, useRef, useState } from "react";
import { api, isTauri, onEvent } from "../lib/api";

export interface UseVoiceOptions {
  /** Voice can be turned off in Settings. */
  enabled: boolean;
  /** Called once when the clip has been turned into text. */
  onFinal?: (text: string) => void;
}

export interface UseVoice {
  recording: boolean;
  /** Plain error message shown in the bar, or null. */
  error: string | null;
  /** True while the microphone stream is opening. */
  starting: boolean;
  /** True while the recorded clip is being turned into text. */
  transcribing: boolean;
  start: () => Promise<void>;
  stop: () => void;
  toggle: () => void;
  clearError: () => void;
}

const NO_SPEECH_ERROR = "I did not hear anything. Hold the icon or the talk key, speak, then let go.";
const STT_ERROR = "Speech-to-text is not ready. Check Settings → Voice.";

function pickMimeType(): string {
  if (typeof MediaRecorder === "undefined") return "";
  const candidates = [
    "audio/webm;codecs=opus",
    "audio/webm",
    "audio/mp4",
    "audio/ogg;codecs=opus",
  ];
  for (const c of candidates) {
    try {
      if (MediaRecorder.isTypeSupported(c)) return c;
    } catch {
      /* ignore */
    }
  }
  return "";
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error ?? new Error("read failed"));
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.readAsDataURL(blob);
  });
}

export function useVoice({ enabled, onFinal }: UseVoiceOptions): UseVoice {
  const [recording, setRecording] = useState(false);
  const [starting, setStarting] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const recorderRef = useRef<MediaRecorder | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const mimeRef = useRef("");
  const shouldSendRef = useRef(false);
  // Bumped on stop so a start() that is still opening the mic cancels itself.
  const startSeq = useRef(0);
  const transcribingRef = useRef(false);
  const onFinalRef = useRef(onFinal);
  onFinalRef.current = onFinal;

  const cleanupStream = useCallback(() => {
    if (streamRef.current) {
      streamRef.current.getTracks().forEach((t) => t.stop());
      streamRef.current = null;
    }
    recorderRef.current = null;
  }, []);

  const stop = useCallback(() => {
    startSeq.current += 1;
    const rec = recorderRef.current;
    setStarting(false);
    if (!rec) {
      setRecording(false);
      return;
    }
    setRecording(false);
    if (rec.state === "inactive") return;
    shouldSendRef.current = true;
    try {
      rec.stop();
    } catch {
      shouldSendRef.current = false;
      chunksRef.current = [];
      cleanupStream();
    }
  }, [cleanupStream]);

  const start = useCallback(async () => {
    if (!enabled) {
      setError("Voice is off in Settings.");
      return;
    }
    if (recorderRef.current || transcribingRef.current) return;
    if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) {
      setError("Mic off — no microphone access here.");
      return;
    }
    if (!isTauri()) {
      setError("Mic off — voice needs the Sidekick app.");
      return;
    }
    if (typeof MediaRecorder === "undefined") {
      setError("Mic off — recording is not supported here.");
      return;
    }
    setError(null);
    chunksRef.current = [];
    shouldSendRef.current = false;
    setStarting(true);
    const seq = ++startSeq.current;
    try {
      // Ask macOS natively first: this shows the system prompt the first time and
      // adds Sidekick to Settings > Privacy & Security > Microphone.
      try {
        await api.requestMicrophone();
      } catch {
        /* fall through to getUserMedia, which reports its own error */
      }
      if (seq !== startSeq.current) return;
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
        },
      });
      if (seq !== startSeq.current) {
        stream.getTracks().forEach((t) => t.stop());
        return;
      }
      streamRef.current = stream;
      const mime = pickMimeType();
      const rec = mime
        ? new MediaRecorder(stream, { mimeType: mime })
        : new MediaRecorder(stream);
      recorderRef.current = rec;
      mimeRef.current = rec.mimeType || mime || "audio/webm";

      rec.ondataavailable = (ev: BlobEvent) => {
        if (ev.data && ev.data.size > 0) chunksRef.current.push(ev.data);
      };
      rec.onerror = () => {
        shouldSendRef.current = false;
        chunksRef.current = [];
        setError("Mic off — recording failed.");
        setRecording(false);
        cleanupStream();
      };
      rec.onstop = () => {
        cleanupStream();
        setRecording(false);
        if (!shouldSendRef.current) {
          chunksRef.current = [];
          return;
        }
        shouldSendRef.current = false;
        const mimeUsed = rec.mimeType || mimeRef.current || "audio/webm";
        const chunks = chunksRef.current;
        chunksRef.current = [];
        const blob =
          chunks.length === 1 ? chunks[0] : new Blob(chunks, { type: mimeUsed });
        if (!blob || blob.size === 0) {
          setError(NO_SPEECH_ERROR);
          return;
        }
        transcribingRef.current = true;
        setTranscribing(true);
        void blobToBase64(blob)
          .then((b64) => api.sttTranscribe(b64, mimeUsed, true))
          .then((res) => {
            const text = (res?.text ?? "").trim();
            if (text) {
              setError(null);
              onFinalRef.current?.(text);
            } else {
              setError(NO_SPEECH_ERROR);
            }
          })
          .catch(() => {
            setError(STT_ERROR);
          })
          .finally(() => {
            transcribingRef.current = false;
            setTranscribing(false);
          });
      };
      rec.start();
      setRecording(true);
    } catch (err) {
      if (seq !== startSeq.current) return;
      cleanupStream();
      setRecording(false);
      const name = (err as { name?: string } | null)?.name ?? "";
      if (name === "NotAllowedError" || name === "SecurityError") {
        setError("Mic off — allow microphone access in Settings.");
      } else if (name === "NotFoundError") {
        setError("Mic off — no microphone found.");
      } else {
        setError("Mic off — could not open the microphone.");
      }
    } finally {
      if (seq === startSeq.current) setStarting(false);
    }
  }, [enabled, cleanupStream]);

  const toggle = useCallback(() => {
    if (recorderRef.current) stop();
    else if (!transcribingRef.current) void start();
  }, [start, stop]);

  const clearError = useCallback(() => setError(null), []);

  // The bar listens for the global "hotkey" event {"name":"talk"} to toggle talk.
  useEffect(() => {
    let alive = true;
    let unsub: (() => void) | undefined;
    void onEvent<{ name?: string }>("hotkey", (p) => {
      if (!alive) return;
      if (p?.name === "talk") {
        if (recorderRef.current) stop();
        else if (!transcribingRef.current) void start();
      }
    }).then((un) => {
      if (!alive) un();
      else unsub = un;
    });
    return () => {
      alive = false;
      if (unsub) unsub();
    };
  }, [start, stop]);

  // Stop cleanly if the window closes while recording.
  useEffect(() => {
    return () => {
      shouldSendRef.current = false;
      if (recorderRef.current) {
        try {
          recorderRef.current.stop();
        } catch {
          /* ignore */
        }
      }
      if (streamRef.current) {
        streamRef.current.getTracks().forEach((t) => t.stop());
      }
    };
  }, []);

  return { recording, error, starting, transcribing, start, stop, toggle, clearError };
}
