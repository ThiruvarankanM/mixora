for _, input in ipairs(mixora.state().inputs) do
  mixora.set_preview({ input = input.id })
  mixora.transition({ kind = "fade", duration_ms = 500 })
  mixora.sleep(3000)
end
