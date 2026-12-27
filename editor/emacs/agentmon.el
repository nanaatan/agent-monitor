;;; agentmon.el --- thin client of `agent-monitor rows'  -*- lexical-binding: t -*-
;; No task logic: it runs the list command, reads one JSON object per line and draws the task rows. Needs Emacs 27 or later.
(require 'json)
(require 'filenotify)

(defvar agentmon-bin "agent-monitor")
(defvar agentmon-store nil "The store folder; default-directory when nil.")
(defvar agentmon-rows nil)
(defvar agentmon-seq nil "The seq of the view last read; a write carries it.")

(defun agentmon-feed (st chunk)
  "Add CHUNK to ST, a cons of the unfinished tail and the reversed rows; a partial line waits for its newline."
  (let ((data (concat (car st) chunk)) (pos 0) nl)
    (while (setq nl (string-search "\n" data pos))
      (condition-case nil ; an unreadable line is skipped, unknown keys stay unused
          (push (json-parse-string (substring data pos nl) :object-type 'hash-table) (cdr st))
        (error nil))
      (setq pos (1+ nl)))
    (setcar st (substring data pos))
    st))

(defun agentmon-refresh (&optional done)
  "Run the list command again; the hello row sets `agentmon-seq', then DONE gets the rows."
  (let ((st (cons "" nil)) (default-directory (or agentmon-store default-directory)))
    (make-process
     :name "agentmon" :command (list agentmon-bin "rows") :connection-type 'pipe :noquery t
     :filter (lambda (_p chunk) (agentmon-feed st chunk))
     :sentinel (lambda (p _e)
                 (unless (process-live-p p)
                   (agentmon-feed st "\n")
                   (setq agentmon-rows (nreverse (cdr st))
                         agentmon-seq (and agentmon-rows (gethash "seq" (car agentmon-rows))))
                   (when done (funcall done agentmon-rows)))))))

(defun agentmon-write (&rest args)
  "One-shot write; it carries the seq of the view it was drawn from and the store refuses a stale one."
  (let ((default-directory (or agentmon-store default-directory)))
    (with-temp-buffer
      (let ((code (apply #'call-process agentmon-bin nil t nil "do" (append args (list "--expect" (format "%s" agentmon-seq))))))
        (message "%s" (string-trim (buffer-string)))
        code))))

(defun agentmon-watch (path redraw &optional seconds)
  "Run the list command again SECONDS (default 0.2) after PATH changes."
  (let (timer)
    (file-notify-add-watch
     path '(change)
     (lambda (_e) (when timer (cancel-timer timer))
       (setq timer (run-with-timer (or seconds 0.2) nil #'agentmon-refresh redraw))))))

(defun agentmon-show (rows)
  (with-current-buffer (get-buffer-create "*agentmon*")
    (erase-buffer)
    (dolist (r rows)
      (when (equal (gethash "t" r) "task")
        (insert (make-string (* 2 (gethash "depth" r)) ?\s) (gethash "title" r) " [" (gethash "status" r) "] " (format "%d" (gethash "id" r)) "\n")))
    (pop-to-buffer (current-buffer))))

(defun agentmon ()
  (interactive)
  (agentmon-refresh #'agentmon-show))

(provide 'agentmon)
;;; agentmon.el ends here
