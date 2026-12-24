# frozen_string_literal: true

# Tells NotepadEX's Test Explorer about each test as RSpec or Minitest runs
# it: one JSON object a line, in the file NOTEPADEX_TEST_REPORT names. With
# NOTEPADEX_COVERAGE, a folder, it also writes there which lines ran, as
# Ruby's own Coverage counts them.
require 'json'

module NotepadexTests
  ROOT = Dir.pwd
  LOCK = Mutex.new

  def self.write(line)
    path = ENV['NOTEPADEX_TEST_REPORT']
    return unless path

    text = JSON.generate(line.compact)
    LOCK.synchronize { File.open(path, 'a:UTF-8') { |f| f.write(text + "\n") } }
  rescue JSON::GeneratorError, EncodingError
    line = line.transform_values { |v| v.is_a?(String) ? v.dup.force_encoding('UTF-8').scrub : v }
    text = JSON.generate(line.compact)
    LOCK.synchronize { File.open(path, 'a:UTF-8') { |f| f.write(text + "\n") } }
  end

  # The first place of a backtrace that is in the project: file and line.
  def self.place(backtrace)
    (backtrace || []).each do |l|
      file, line = l.match(/\A(.+?):(\d+)/)&.captures
      next unless file

      file = File.expand_path(file, ROOT)
      return { failed_in: file, failed_at: line.to_i } if file.start_with?("#{ROOT}/") && !file.include?('/vendor/')
    end
    {}
  end

  def self.failure(error, trace)
    message = error.message.to_s.strip
    shown = (trace || []).reject { |l| l.include?('/gems/') || l.include?('ruby_plugin.rb') }
    { message: message, output: "#{message}\n\n#{shown.join("\n")}".strip }.merge(place(trace))
  end

  def self.start_coverage
    return unless ENV['NOTEPADEX_COVERAGE']

    require 'coverage'
    Coverage.start(lines: true, branches: true)
  rescue StandardError
    nil # it runs already: SimpleCov started it
  end

  def self.write_coverage
    dir = ENV['NOTEPADEX_COVERAGE']
    return unless dir && defined?(Coverage) && Coverage.running?

    files = Coverage.peek_result.filter_map do |file, found|
      next if !file.start_with?("#{ROOT}/") || file.include?('/vendor/')

      lines = found.is_a?(Hash) ? found[:lines] : found
      branches = found.is_a?(Hash) ? found[:branches] || {} : {}
      partial = branches.filter_map do |from, to|
        from[2] if to.values.any?(&:zero?) && !to.values.all?(&:zero?)
      end
      [file, { lines: lines, partial: partial.uniq }]
    end
    File.write(File.join(dir, "coverage-#{Process.pid}.json"), JSON.generate(files.to_h))
  end
end

NotepadexTests.start_coverage

if defined?(RSpec::Core)
  class NotepadexFormatter
    RSpec::Core::Formatters.register self, :example_started, :example_finished, :close

    def initialize(_output); end

    def example_started(told)
      NotepadexTests.write(about(told.example).merge(outcome: 'start'))
    end

    def example_finished(told)
      example = told.example
      result = example.execution_result
      line = about(example).merge(outcome: result.status.to_s, seconds: result.run_time)
      case result.status
      when :failed
        error = result.exception
        line.merge!(NotepadexTests.failure(error, error.backtrace))
      when :pending
        line[:message] = result.pending_message.to_s
      end
      NotepadexTests.write(line)
    end

    def close(_told)
      NotepadexTests.write_coverage
    end

    private

    def about(example)
      groups = []
      group = example.example_group
      while group && group != RSpec::Core::ExampleGroup
        groups.unshift(group.description)
        group = group.superclass
      end
      file = example.metadata[:rerun_file_path].to_s
      own = example.metadata[:file_path] == file
      {
        file: File.expand_path(file, NotepadexTests::ROOT),
        line: own ? example.metadata[:line_number] : nil,
        path: groups + [example.description]
      }
    end
  end
else
  require 'minitest/autorun'

  class NotepadexReporter < Minitest::AbstractReporter
    def prerecord(klass, name)
      file, line = klass.instance_method(name).source_location
      told(klass.name, name, file, line, outcome: 'start')
    rescue NameError
      nil
    end

    def record(result)
      file, line = result.source_location
      more = { seconds: result.time, outcome: 'passed' }
      failure = result.failure
      if result.skipped?
        more.update(outcome: 'skipped', message: failure.message.to_s)
      elsif failure
        error = failure.respond_to?(:error) ? failure.error : failure
        more.update(NotepadexTests.failure(error, error.backtrace))
        # the assertion itself, not what is called by it
        at = failure.location.to_s.match(/\A(.+):(\d+)/)&.captures
        more.update(failed_in: File.expand_path(at[0]), failed_at: at[1].to_i) if at && !failure.respond_to?(:error)
        more[:outcome] = 'failed'
      end
      told(result.klass, result.name, file, line, **more)
    end

    def report
      NotepadexTests.write_coverage
    end

    private

    def told(klass, name, file, line, **more)
      file = File.expand_path(file.to_s, NotepadexTests::ROOT)
      NotepadexTests.write({ class: klass.to_s, name: name.to_s, file: file, line: line }.merge(more))
    end
  end

  module Minitest
    def self.plugin_notepadex_init(_options)
      reporter << NotepadexReporter.new
    end
  end
  Minitest.extensions << 'notepadex'

  cut = ARGV.index('--') || ARGV.size
  files = ARGV.slice!(0..cut)
  files.delete('--')
  files.each { |f| require File.expand_path(f) }
end
