" Thin Vim client of `agent-monitor rows`: no task logic. Needs Vim 8.1 with +job and json_decode.
let g:agentmon_bin = get(g:, 'agentmon_bin', 'agent-monitor')
let g:agentmon_rows = []
let g:agentmon_seq = ''

" Add a stdout chunk to the state; every complete line becomes one row, a partial line waits for its newline.
function! agentmon#feed(st, chunk) abort
  let l:data = a:st.tail . a:chunk
  let l:pos = 0
  while 1
    let l:nl = stridx(l:data, "\n", l:pos)
    if l:nl < 0 | break | endif
    try
      let l:row = json_decode(strpart(l:data, l:pos, l:nl - l:pos))
      if type(l:row) == v:t_dict | call add(a:st.rows, l:row) | endif
    catch
    endtry
    let l:pos = l:nl + 1
  endwhile
  let a:st.tail = strpart(l:data, l:pos)
endfunction

" Run the list command again; the hello row sets g:agentmon_seq, then Done(rows) runs when given.
function! agentmon#refresh(...) abort
  let l:st = {'tail': '', 'rows': [], 'done': get(a:, 1, v:null)}
  call job_start([g:agentmon_bin, 'rows'], {
        \ 'env': {'AGENT_MONITOR_STORE': get(g:, 'agentmon_store', getcwd())},
        \ 'out_mode': 'raw',
        \ 'out_cb': {_, d -> agentmon#feed(l:st, d)},
        \ 'exit_cb': {_, c -> agentmon#finish(l:st, c)}})
endfunction

function! agentmon#finish(st, code) abort
  call agentmon#feed(a:st, "\n")
  let g:agentmon_rows = a:st.rows
  let g:agentmon_seq = empty(a:st.rows) ? '' : a:st.rows[0].seq
  if a:st.done isnot v:null | call a:st.done(a:st.rows) | endif
endfunction

" One-shot write; it carries the seq of the view it was drawn from and the store refuses a stale one.
function! agentmon#write(args) abort
  let l:out = systemlist(join(map([g:agentmon_bin, 'do'] + a:args + ['--expect', g:agentmon_seq], 'shellescape(v:val)'), ' '))
  echo join(l:out, "\n")
endfunction

function! agentmon#show(rows) abort
  let l:lines = []
  for l:r in a:rows
    if l:r.t ==# 'task' | call add(l:lines, repeat('  ', l:r.depth) . l:r.title . ' [' . l:r.status . '] ' . l:r.id) | endif
  endfor
  new
  setlocal buftype=nofile
  call setline(1, l:lines)
endfunction

command! Agentmon call agentmon#refresh(function('agentmon#show'))
