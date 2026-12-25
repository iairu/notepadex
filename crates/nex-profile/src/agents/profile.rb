# NotepadEX's profiler, which RUBYOPT has every Ruby load first. A thread
# looks at what the other threads do and writes it down.
module NotepadexProfile
  FOLDER = ENV["NOTEPADEX_PROFILE_DIR"]

  def self.now
    Process.clock_gettime(Process::CLOCK_MONOTONIC)
  end

  def self.start
    @stacks = Hash.new(0.0)
    @samples = 0
    @name = "ruby-#{Process.pid}-#{(now * 1e6).to_i}.nexprof"
    @lock = Mutex.new
    @thread = Thread.new { watch }
    @thread.priority = 3
    @thread.report_on_exception = false
  end

  def self.watch
    last = now
    due = last + 0.5
    pause = 1.0
    loop do
      sleep 0.002
      time = now
      sample(time - last)
      last = time
      next if time < due
      write
      # writing takes a twentieth of the time at the most
      last = now
      pause = [pause, (last - time) * 20].max
      due = last + pause
    end
  end

  def self.sample(seconds)
    seen = false
    Thread.list.each do |t|
      next if t == @thread || (t != Thread.main && t.status == "sleep")
      places = t.backtrace_locations
      next if places.nil? || places.empty?
      key = places.map { |l| [l.label, l.absolute_path || l.path, l.lineno] }
      @lock.synchronize { @stacks[key] += seconds }
      seen = true
    end
    @samples += 1 if seen
  end

  def self.write
    require "json"
    stacks = @lock.synchronize { @stacks.to_a }
    return if stacks.empty?
    frames = {}
    out = stacks.map do |key, seconds|
      [key.reverse.map { |f| frames[f] ||= frames.size }, seconds]
    end
    name = File.join(FOLDER, @name)
    names = frames.keys.map { |n, f, l| [n.to_s, f.to_s, l || 0, 0] }
    File.write(name + ".new", JSON.generate("clock" => "wall", "samples" => @samples, "frames" => names, "stacks" => out))
    File.rename(name + ".new", name)
  rescue StandardError
    nil
  end

  # a process that was forked
  module Forked
    def _fork
      pid = super
      NotepadexProfile.start if pid == 0
      pid
    end
  end
end

if NotepadexProfile::FOLDER
  NotepadexProfile.start
  Process.singleton_class.prepend(NotepadexProfile::Forked) if Process.respond_to?(:_fork)
  at_exit { NotepadexProfile.write }
end
