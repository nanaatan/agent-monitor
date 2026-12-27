" Real Vim: vim -u NONE -N -n --not-a-term -S tests/editor/test.vim, with $ROWS_FILE, $STORE and $BIN set (tests/editor/run.sh does it).
set runtimepath^=editor/vim
" readfile 'b' ends with an empty item when the file ends with a newline, so the join keeps that last newline
let s:text = join(readfile($ROWS_FILE, 'b'), "\n")
let s:lines = len(split(s:text, "\n"))
for s:off in range(0, len(s:text))
  let s:st = {'tail': '', 'rows': []}
  call agentmon#feed(s:st, strpart(s:text, 0, s:off))
  call agentmon#feed(s:st, strpart(s:text, s:off))
  if len(s:st.rows) != s:lines || s:st.tail != ''
    call writefile(['vim FAIL split at ' . s:off], '/dev/stderr') | cquit
  endif
endfor
let s:st = {'tail': '', 'rows': []}
call agentmon#feed(s:st, "{\"t\":\"x\",\"new\":1}\n{\"t\":\"hello\",\"v\":1,\"seq\":7}\n{\"t\":\"tas")
if len(s:st.rows) != 2 || s:st.tail != '{"t":"tas' | call writefile(['vim FAIL corrupt tail'], '/dev/stderr') | cquit | endif

let g:agentmon_bin = $BIN
let g:agentmon_store = $STORE
let s:got = []
call agentmon#refresh({rows -> extend(s:got, rows)})
let s:n = 0
while empty(s:got) && s:n < 1000 | sleep 10m | let s:n += 1 | endwhile
if empty(s:got) || s:got[0].t !=# 'hello' || g:agentmon_seq != s:got[0].seq
  call writefile(['vim FAIL refresh'], '/dev/stderr') | cquit
endif
let s:seq = g:agentmon_seq
call agentmon#write(['1', 'log', 'from vim'])
let s:out = execute('call agentmon#write(["1", "log", "stale"])')
if s:out !~# 'stale' | call writefile(['vim FAIL a stale write was accepted: ' . s:out], '/dev/stderr') | cquit | endif
call writefile(['vim ok: ' . len(s:text) . ' bytes split at every offset, ' . len(s:got) . ' rows, seq ' . s:seq], '/dev/stdout')
quit
