# Blackbox

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

BlackboardChina users saving course materials locally; operators downloading batches of G-numbers; users exporting course instructions to compatible agent harnesses.

## Product Purpose

A Windows Electron application for discovering courses, selecting files and instructions, and saving them locally. The React renderer also supports an explicitly labeled offline demonstration.

## Operating Context

Downloads, Submissions, Automation, Agents and Settings are the five existing views. Agents covers the MCP server configuration, the agent submission switch, the managed skill and the read-only export. Settings includes credentials, courses, diagnostics and updates. Download stages are preparation, courses, files, transfer and summary.

## Capabilities and Constraints

Preserve current behavior, product copy, saved data, the window.blackboxGui bridge, and data-testid selectors. The minimum desktop viewport is 980 × 680. Bundle the licensed Satoshi font and icons locally; request no runtime visual assets. Visual changes belong in the renderer. Packaging must contain the full runtime dependency closure. The app targets Windows and uses the installed Microsoft Edge.

## Brand Commitments

Blackbox retains its name and app icon. The current direction is dark, compact and native: Windows 11 Mica material, a thin title bar with tabs, fine lines, cobalt actions and maximum room for data.

## Product Principles

- Downloads and settings remain clear and usable while visual presentation changes.
- Preserve file selection, cancellation, automation isolation and secure credential behavior.
- Keep data tables legible and keyboard interaction reliable.
- Validate the packaged application, not only source builds.

## Accessibility & Inclusion

Visible keyboard focus, reduced-motion support, accessible labels, readable contrast and bounded desktop layouts.
